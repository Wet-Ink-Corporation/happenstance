//! The paged read stream.
//!
//! # Pages, and no transaction between them
//!
//! A read is a run of statements, each answering one page: at most
//! [`PAGE_ROWS`] events and, unless the first alone is larger, [`PAGE_BYTES`]
//! bytes of them. Each statement takes a connection from the pool and gives it
//! back before the page is handed out. So a slow consumer holds a page of
//! memory and nothing on the server: no connection, no transaction, nothing
//! that keeps `VACUUM` from cleaning up.
//!
//! Until `0.9.0` a read was a server-side cursor in a `REPEATABLE READ`
//! transaction, which it held until the stream ended (#601).
//!
//! # Why the pages are one snapshot
//!
//! ES-11 asks that one read see one state of the store. The first page's
//! statement answers the ceiling with its rows: the visibility frontier as that
//! statement saw it. Every later page stops there. That is enough only because
//! nothing can appear at or below the frontier once it has been seen, which is
//! ES-10 and what migration 5's write order buys. The cursor was needed while
//! that did not hold (#570).
//!
//! One thing is not frozen: an event **removed** outside the port while a read
//! is under way (ADR-0028) is missing from a page not yet asked for.
//!
//! # Why the work is spawned
//!
//! ES-11 fixes the state no later than the first poll, and the conformance
//! rules exploit the gap: poll once, append, then drain. A future polled inline
//! advances only while someone polls it, so its first statement would be sent
//! during the drain, after the append. So a page is **handed to the runtime**,
//! and every other operation of this store is too: the read's task was queued
//! first. It also serves a caller with no runtime of its own, because `sqlx`
//! panics without one and the concurrency family polls from raw threads.
//!
//! A stream dropped while a page is on its way leaves that one statement to
//! finish. Nobody receives its answer, and the connection goes back to the pool
//! on the runtime, which is where `sqlx` needs to be to return it.
//!
//! The state machine is written by hand rather than with
//! [`futures_util::stream::unfold`], which would make the type unnameable.
//!
//! [`futures_util::stream::unfold`]: https://docs.rs/futures-util/0.3/futures_util/stream/fn.unfold.html

use std::fmt;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::vec;

use futures_core::Stream;
use happenstance_core::{
    Event, EventId, Query, ReadOptions, RecordedAt, SequencePosition, SequencedEvent, StoreId, Tag,
    Tags,
};
use sqlx::PgPool;
use sqlx::Row as _;
use sqlx::postgres::PgRow;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

use crate::error::PostgresEventStoreError;
use crate::event_store::{SchemaCheck, Visibility, position_from_row};
use crate::query_sql::Param;

/// The most events in one page.
///
/// Large enough that a replay is not a round trip per event.
pub(crate) const PAGE_ROWS: usize = 1024;

/// The most bytes of payload, metadata and tags in one page, unless its first
/// event alone is larger: 8 MiB, as a page of write groups is (#566, #665).
///
/// So one read holds about this much, however slow its consumer is.
pub(crate) const PAGE_BYTES: usize = 8 * 1024 * 1024;

/// A read between two pages: what was asked for, and how far it has come.
#[derive(Debug)]
struct Pages {
    pool: PgPool,
    /// The runtime captured by the store that made this read: the fallback for
    /// a poll on a thread that has none, as the concurrency family's are.
    runtime: Option<Handle>,
    /// Whether this read carries the visibility frontier.
    visibility: Visibility,
    /// What the store's handle knows about its schema's version, shared with
    /// it, so a read can be the handle's first use.
    schema: SchemaCheck,
    query: Query,
    /// As the caller gave them, but for `limit`, which is what is left of it.
    options: ReadOptions,
    /// `None` until the first page has answered.
    passed: Option<Passed>,
}

/// What the pages so far have fixed for the ones to come.
#[derive(Debug, Clone, Copy)]
struct Passed {
    /// The frontier the first page saw. No page looks above it.
    ceiling: i64,
    /// The last position handed out.
    last: i64,
}

/// One page's rows, and the read to go on with if there can be more.
type Page = (Option<Box<Pages>>, Vec<PgRow>);

impl Pages {
    /// Reads the next page.
    async fn next(mut self: Box<Self>) -> Result<Page, PostgresEventStoreError> {
        let mut connection = self.pool.acquire().await?;
        self.schema.once(&mut *connection).await?;

        let (sql, params) = self.sql();
        // Not kept as a prepared statement. Its text names positions, so the
        // cache would fill with statements nobody sends again.
        let mut statement = sqlx::query(&sql).persistent(false);
        for param in params {
            statement = match param {
                Param::EventType(value) => statement.bind(value),
                Param::Tags(values) => statement.bind(values),
            };
        }
        let rows = statement.fetch_all(&mut *connection).await?;

        let Some(last) = rows.last() else {
            return Ok((None, rows));
        };
        self.options.limit = self
            .options
            .limit
            .map(|left| left.saturating_sub(rows.len()));
        let ceiling: Option<i64> = last.try_get("ceiling")?;
        let Some(ceiling) = ceiling.filter(|_| self.options.limit != Some(0)) else {
            return Ok((None, rows));
        };
        self.passed = Some(Passed {
            ceiling,
            last: last.try_get("position")?,
        });
        Ok((Some(self), rows))
    }

    /// The next page's statement, and the parameters it binds.
    ///
    /// * `top` is the ceiling: the frontier on the first page, evaluated once,
    ///   and the answer to it on the others.
    /// * `page` is the next events that match, up to the page's rows.
    /// * `sized` adds up their bytes in the order they are handed out, and what
    ///   passes [`PAGE_BYTES`] is left to the next page. The first event stays
    ///   whatever its size, or the read would end at it. `octet_length` of a
    ///   `bytea` reads the length from its TOAST pointer, so no payload is read
    ///   to be left out.
    ///
    /// The answer names the ceiling only if it may not be the last: `page` was
    /// full, or its bytes cut it.
    fn sql(&self) -> (String, Vec<Param>) {
        let mut next = 1;
        let predicate = crate::query_sql::predicate(&self.query, &mut next);
        let mut clauses = vec![predicate.sql().to_owned()];

        // `from` and `to` are both **inclusive**, in both directions, and both
        // are range predicates over positions rather than index seeks: the
        // specification permits gaps, this is the adapter that produces them, so
        // a position the caller names may not exist.
        //
        // Their roles do not swap with direction; their *position-order*
        // comparisons do. `from` is always the STARTING bound and `to` always
        // the STOPPING one, so reading backwards the read begins at the newest
        // event at or below `from` and stops at `to`. Copying the forward
        // branch's `position <= to` into the backward one is the bug ES-8's
        // `Rejects:` describes one bound over, and only
        // `read_to_under_backwards_bounds_the_older_end` sees it.
        let (start_op, stop_op, past_op, order) = if self.options.backwards {
            ("<=", ">=", "<", "DESC")
        } else {
            (">=", "<=", ">", "ASC")
        };
        if let Some(from) = self.options.from {
            clauses.push(format!("position {start_op} {}", as_i64(from)));
        }
        if let Some(to) = self.options.to {
            clauses.push(format!("position {stop_op} {}", as_i64(to)));
        }
        let top = match self.passed {
            None => {
                clauses.push("position <= (SELECT position FROM top)".to_owned());
                self.visibility.ceiling().to_owned()
            }
            // The numbers in both places, and not a second look at `top`: the
            // planner knows what a number leaves of the log.
            Some(Passed { ceiling, last }) => {
                clauses.push(format!("position <= {ceiling}"));
                clauses.push(format!("position {past_op} {last}"));
                format!("SELECT {ceiling}::bigint AS position")
            }
        };

        let sql = format!(
            "WITH top AS ({top}), \
             page AS (SELECT {SELECTED_COLUMNS} FROM event WHERE {clauses} \
             ORDER BY position {order} LIMIT {rows}), \
             sized AS (SELECT *, count(*) OVER () AS matched, row_number() OVER so_far AS nth, \
             sum(octet_length(data) + coalesce(octet_length(metadata), 0) \
             + octet_length(array_to_string(tags, ''))) OVER so_far AS through FROM page \
             WINDOW so_far AS (ORDER BY position {order} ROWS UNBOUNDED PRECEDING)) \
             SELECT {SELECTED_COLUMNS}, CASE WHEN matched = {rows} \
             OR count(*) OVER () < matched THEN (SELECT position FROM top) END AS ceiling \
             FROM sized WHERE nth = 1 OR through <= {PAGE_BYTES} \
             ORDER BY position {order}",
            clauses = clauses.join(" AND "),
            rows = self
                .options
                .limit
                .map_or(PAGE_ROWS, |left| left.min(PAGE_ROWS)),
        );
        (sql, predicate.params().to_vec())
    }
}

/// Where the stream is.
enum ReadState {
    /// Between two pages, or never polled. Holds no connection.
    Idle(Box<Pages>),
    /// A page is on its way, on the runtime.
    Fetching(JoinHandle<Result<Page, PostgresEventStoreError>>),
    /// Handing out a page. Holds no connection.
    Draining {
        next: Option<Box<Pages>>,
        rows: vec::IntoIter<PgRow>,
    },
    /// Exhausted or failed.
    Done,
}

/// The stream [`PostgresEventStore::read`] returns.
///
/// Lazy: constructing one performs no I/O. The first poll asks for the first
/// page, and each page after that is asked for when the one before has been
/// handed out. Between pages it holds no connection and no transaction. See the
/// [module documentation](self) for what a page is and why they agree.
///
/// [`PostgresEventStore::read`]: crate::event_store::PostgresEventStore
pub struct PgReadStream {
    state: ReadState,
}

// Hand-written because a `PgRow`'s own `Debug` prints the row's bytes. The state
// name is the only part a reader debugging a stuck replay actually wants.
impl fmt::Debug for PgReadStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = match self.state {
            ReadState::Idle(_) => "Idle",
            ReadState::Fetching(_) => "Fetching",
            ReadState::Draining { .. } => "Draining",
            ReadState::Done => "Done",
        };
        f.debug_struct("PgReadStream")
            .field("state", &state)
            .finish()
    }
}

impl PgReadStream {
    /// Captures what the read needs, without doing any of it.
    pub(crate) fn new(
        pool: PgPool,
        runtime: Option<Handle>,
        visibility: Visibility,
        schema: SchemaCheck,
        query: &Query,
        options: ReadOptions,
    ) -> Self {
        Self {
            state: ReadState::Idle(Box::new(Pages {
                pool,
                runtime,
                visibility,
                schema,
                query: query.clone(),
                options,
                passed: None,
            })),
        }
    }

    /// The payload and metadata bytes of the events this stream holds and has
    /// not handed out.
    #[cfg(all(test, feature = "sync"))]
    pub(crate) fn held_bytes(&self) -> usize {
        let ReadState::Draining { rows, .. } = &self.state else {
            return 0;
        };
        rows.as_slice()
            .iter()
            .map(|row| {
                let event = decode_row(row)
                    .expect("a row this store wrote decodes")
                    .event;
                let metadata = event
                    .metadata()
                    .map_or(0, happenstance_core::bytes::Bytes::len);
                event.data().len() + metadata
            })
            .sum()
    }
}

impl Stream for PgReadStream {
    type Item = Result<SequencedEvent, PostgresEventStoreError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        // Nothing here borrows from itself, so every field is `Unpin` and
        // `get_mut` needs no `unsafe`, which is `forbid`den anyway.
        let this = self.get_mut();

        loop {
            // Taking the state by value is what lets it be moved into its own
            // next step. `Done` is the correct thing to leave behind: every arm
            // either restores a state or returns a terminal value.
            match std::mem::replace(&mut this.state, ReadState::Done) {
                ReadState::Idle(pages) => {
                    // Spawned, not merely constructed: the module documentation
                    // says why that is ES-11's whole content.
                    //
                    // The caller's own runtime first (ADR-0081, on ADR-0022 §9),
                    // then the store's captured handle, and only then an error.
                    // `read` may legally be polled with neither.
                    let handle = Handle::try_current().ok().or_else(|| pages.runtime.clone());
                    let Some(handle) = handle else {
                        return Poll::Ready(Some(Err(PostgresEventStoreError::NoRuntime)));
                    };
                    this.state = ReadState::Fetching(handle.spawn(pages.next()));
                }
                ReadState::Fetching(mut page) => match Pin::new(&mut page).poll(cx) {
                    Poll::Pending => {
                        this.state = ReadState::Fetching(page);
                        return Poll::Pending;
                    }
                    // The spawned task panicked or was cancelled. Neither is an
                    // adapter defect the caller can act on, but silently ending
                    // the stream would look like an empty log.
                    Poll::Ready(Err(join)) => {
                        return Poll::Ready(Some(Err(PostgresEventStoreError::Worker(join))));
                    }
                    Poll::Ready(Ok(Err(error))) => return Poll::Ready(Some(Err(error))),
                    Poll::Ready(Ok(Ok((next, rows)))) => {
                        this.state = ReadState::Draining {
                            next,
                            rows: rows.into_iter(),
                        };
                    }
                },
                ReadState::Draining { next, mut rows } => match rows.next() {
                    Some(row) => {
                        this.state = ReadState::Draining { next, rows };
                        return Poll::Ready(Some(decode_row(&row)));
                    }
                    None => this.state = next.map_or(ReadState::Done, ReadState::Idle),
                },
                ReadState::Done => return Poll::Ready(None),
            }
        }
    }
}

/// The columns every read selects, in the order [`decode_row`] expects them.
///
/// Named once because the `SELECT` and the decoder must agree, and a positional
/// decode against a drifting projection list is a class of bug that shows up as
/// a type error only when the two happen to differ in type.
pub(crate) const SELECTED_COLUMNS: &str = "position, event_type, data, metadata, tags, \
                                origin_store, origin_position, recorded_at";

/// A position as the `bigint` the schema stores.
fn as_i64(position: SequencePosition) -> i64 {
    i64::try_from(position.get()).unwrap_or(i64::MAX)
}

/// Turns one row into a contract event.
///
/// Every failure here is a **stored** value that no longer satisfies a contract
/// type — a `bigint` position that is zero or negative against a `NonZeroU64`, a
/// `text` event type or tag carrying something validation now rejects. Each gets
/// a named variant rather than a panic, because the alternative to a variant is
/// a panic in a library. Crate-visible: the write-group read decodes with it.
pub(crate) fn decode_row(row: &PgRow) -> Result<SequencedEvent, PostgresEventStoreError> {
    let position = position_from_row(row.try_get::<i64, _>("position")?)?;

    let event_type: String = row.try_get("event_type")?;
    let data: Vec<u8> = row.try_get("data")?;
    let metadata: Option<Vec<u8>> = row.try_get("metadata")?;
    let stored_tags: Vec<String> = row.try_get("tags")?;

    let mut event =
        Event::new(event_type.as_str(), data).map_err(PostgresEventStoreError::EventType)?;

    if !stored_tags.is_empty() {
        let tags = stored_tags
            .iter()
            .map(|tag| Tag::new(tag.as_str()))
            .collect::<Result<Tags, _>>()
            .map_err(PostgresEventStoreError::Tag)?;
        event = event.with_tags(tags);
    }

    // `None` and `Some(empty)` are different values and a conformance rule says
    // so, which is why this is a `map` over the `Option` rather than a
    // `unwrap_or_default`.
    if let Some(metadata) = metadata {
        event = event.with_metadata(metadata);
    }

    // The identity columns are nullable, because a replication ingest may hold
    // rows minted elsewhere. A row this store wrote always has both.
    let origin_store: Option<Vec<u8>> = row.try_get("origin_store")?;
    let origin_position: Option<i64> = row.try_get("origin_position")?;
    let id = match (origin_store, origin_position) {
        (Some(store), Some(origin)) => {
            let bytes: [u8; 16] = store
                .as_slice()
                .try_into()
                .map_err(|_| PostgresEventStoreError::MalformedIdentity { len: store.len() })?;
            EventId::new(StoreId::from_bytes(bytes), position_from_row(origin)?)
        }
        _ => return Err(PostgresEventStoreError::UnstampedEvent { position }),
    };

    let recorded_at = RecordedAt::from_millis(row.try_get::<i64, _>("recorded_at")?);
    Ok(SequencedEvent::new(position, id, recorded_at, event))
}

#[cfg(test)]
mod tests {
    use super::PgReadStream;
    use sqlx::{PgPool, Postgres, Transaction};

    /// The named phase-2 attempt, as a compiling call site rather than a claim.
    ///
    /// `SPECIFICATION.md` §4.2 asserts that `sqlx::Pool::begin()` returns
    /// `Transaction<'static, Postgres>`, "which owns its pooled connection and
    /// borrows nothing: a driver with every opportunity to hand back a borrowed
    /// handle chose not to". This function is what makes that testable by the
    /// compiler instead of by reading.
    ///
    /// Two things have to hold for it to build. The `'static` in the return type
    /// must be satisfiable from a transaction begun through a *borrow* of the
    /// pool — if `begin` were `fn begin(&'a self) -> Transaction<'a, DB>` the
    /// inner block would not typecheck. And the pool must be droppable while the
    /// transaction is still alive, which is the operational meaning of "owns its
    /// pooled connection".
    ///
    /// It is never called: there is no database. Naming it in a test is what
    /// instantiates the check.
    async fn begin_borrows_nothing_from_the_pool(
        pool: PgPool,
    ) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
        let batch = {
            let borrowed: &PgPool = &pool;
            borrowed.begin().await?
        };
        drop(pool);
        Ok(batch)
    }

    #[test]
    fn pool_begin_yields_an_owned_transaction() {
        let _ = begin_borrows_nothing_from_the_pool;
    }

    /// The stream must be `Send` or `SendEventStore` cannot be implemented, and
    /// the obligation is written at the definition so it is discharged before
    /// monomorphisation rather than by auto-trait leakage.
    #[test]
    fn read_stream_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<PgReadStream>();
    }
}
