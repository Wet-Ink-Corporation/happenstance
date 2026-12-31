//! The Neon-backed [`EventStore`], and the buffered thing it calls a stream.
//!
//! # Cancellation
//!
//! **A dropped `append` future MAY already have committed, and this adapter
//! cannot tell you which.** ES-23 is `[FROZEN]` and obliges every adapter to
//! state which of its two outcomes it has; this is ours.
//!
//! `append` awaits one `SqlTransport::round_trip`. This crate owns
//! no HTTP client — [`crate::NullTransport`] is the only one in `src/` —
//! so what dropping the future does to a request already in flight is a
//! property of whatever transport a caller supplied, and not something this
//! adapter can promise anything about. The endpoint may well execute the batch
//! and discard the response nobody is waiting for.
//!
//! The window is as long as the append waits for another writer's locks, so a
//! caller's timeout can drop a future whose batch the server then commits.
//!
//! A caller **MUST NOT** read a dropped future as evidence either way. ES-24
//! is the resolution: reissue the identical batch, and let event identity make
//! the reissue idempotent.
//!
//! # Why the bare flavour
//!
//! [`SendEventStore`](happenstance_core::SendEventStore) would require every
//! future this crate produces to be `Send`, and the `wasm32` transport's future
//! is a `wasm_bindgen_futures::JsFuture` wrapping a `Promise`, which is not.
//! Implementing the bare [`EventStore`] once is what lets the same source
//! compile for the host and for `wasm32-unknown-unknown`.
//!
//! Note precisely what that claims. `store.rs:17-18` states the implication in
//! one direction only:
//!
//! ```text
//!     impl SendEventStore  ==>  EventStore comes free
//!     impl EventStore      =/=> SendEventStore  (cannot conjure Send)
//! ```
//!
//! So this crate compiles *for both targets implementing the bare flavour on
//! each*. It does **not** satisfy `SendEventStore` on either target, including
//! the host, even when the transport happens to be `Send` — the impl is written
//! once, on the weaker trait, and there is no way back up.
//!
//! Both halves of that were compiled rather than reasoned about. Asserting
//! `NeonEventStore<NullTransport>: SendEventStore` gives
//! `error[E0277]: the trait bound … is not satisfied`. Trying to *fix* that by
//! adding a second impl — `impl<T: SqlTransport + Send + Sync> SendEventStore
//! for NeonEventStore<T>` alongside the bare one — gives
//! `error[E0119]: conflicting implementations of trait EventStore`, naming
//! `trait_variant`'s blanket `impl<T: SendEventStore> EventStore for T`. The two
//! flavours are therefore **mutually exclusive per type**, not a lattice an
//! adapter can sit at two points of.
//!
//! # The schema
//!
//! Authoritative in `migrations/0001_neon_log.sql`, rendered by
//! [`crate::migration`]. It is not restated here: a prose copy of a schema is a
//! copy that drifts, and this module used to carry one that had drifted into
//! saying `bigserial` with no origin columns, no `recorded_at` and no `xact_id`.
//! What is worth reading before the file: `position` carries **no column
//! default** and is not `bigserial`; a server function draws from the sequence
//! before any row is written; and the row's own `xmin`, which Postgres keeps,
//! is what every read and `head` finds the frontier from.
//!
//! # ES-10, and what this adapter pays for it
//!
//! ES-10 says position order is visibility order: once a reader has seen position
//! *P*, nothing at or below *P* may appear later. `nextval()` allocates **outside**
//! the transaction, so a naive store breaks it — a writer takes 99, a writer that
//! started later takes 100 and commits first, and a reader who conditioned on
//! `after: Some(100)` never sees the 99 that would have violated its boundary.
//!
//! This adapter buys the invariant the same way `happenstance-postgres` does, on
//! the authority of ADR-0024 and ADR-0121: every writer takes its transaction
//! id, then its positions, then writes its rows under a newer id, and a reader
//! stops at the highest row whose id every running transaction is past. Migration
//! 5 carries the argument. What a caller waits for was **measured against this
//! endpoint rather than inherited** — because ADR-0024's staleness numbers were
//! taken against a dedicated container and this is a shared Neon branch carrying
//! a pooler and Neon's own compute processes, either of which could hold
//! `pg_snapshot_xmin` back. Ten append-then-read cycles against the live
//! endpoint: the frontier had already passed the appended position on the first
//! read, ten of ten. The round trip is 80-100 ms and the frontier's own lag is
//! sub-millisecond, so the margin is three orders of magnitude, which is a
//! different situation from the Postgres adapter's and is worth saying rather
//! than assuming.
//!
//! What follows for a caller, unsoftened: [`head`](EventStore::head) reports a
//! **frontier** rather than the highest position assigned, and
//! **read-your-own-writes is not promised**. Both are capability limits rather
//! than defects.
//!
//! # The append is one call, and the condition holds by locks
//!
//! An append is one statement in one round trip: a call of the function
//! migration 5 installs. It locks each event type and tag it writes, shared, and
//! each one its condition names, exclusively. Then it reads the condition, on a
//! snapshot newer than the locks. So a write that could break the condition has
//! either committed, and is seen, or waits. The locks are held for the server's
//! work and never for a round trip.
//!
//! Until `0.9.0` a conditional append was a `SERIALIZABLE` batch of two
//! statements, and that was not enough: Postgres checks a `SERIALIZABLE`
//! transaction only against other `SERIALIZABLE` ones, and an unconditional
//! append and an ingest were not. Either could commit an event a condition had
//! just read as absent (#571).
//!
//! `ProbeThenWriteStore` is a deliberately lost-update store, so it is compiled
//! for this crate's unit tests and nowhere else (`wi-17ec03`). Neither path to
//! it resolves from outside:
//!
//! ```compile_fail,E0432
//! use happenstance_neon::ProbeThenWriteStore;
//! ```
//!
//! ```compile_fail,E0432
//! use happenstance_neon::event_store::ProbeThenWriteStore;
//! ```
//!
//! Stable rustdoc does not check a `compile_fail` error code, so either block
//! above would pass on any error. The same two paths to the real store
//! compile, so the missing name is what fails above:
//!
//! ```
//! use happenstance_neon::NeonEventStore;
//! use happenstance_neon::event_store::NeonReadStream;
//! ```
//!
//! Contenders on one boundary queue for its lock, one commits, and each of the
//! rest then reads the winner's event and answers `ConditionViolated`. Contenders
//! on boundaries with no type or tag in common do not wait for each other, and
//! nothing is retried.

use core::future::Future;
use core::pin::Pin;
use core::task::{Context, Poll};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures_core::Stream;
use happenstance_core::{
    AppendCondition, AppendError, ConditionViolated, Event, EventId, EventStore, Query,
    ReadOptions, RecordedAt, SequencePosition, SequencedEvent, StoreId, StoreLimit, Tag, Tags,
};

use crate::config::NeonConfig;
use crate::error::NeonError;
#[cfg(feature = "sync")]
use crate::insert_sql;
use crate::migration::qualified_settled;
use crate::query_sql::predicate;
use crate::transport::{HttpResponse, SqlRequest, SqlStatement, SqlTransport};
use crate::wire::{ResponseBody, ResultSet};

/// The columns every read selects, and the names the decoder looks them up by.
///
/// Named once because the `SELECT` and the decoder must agree, and a lookup by
/// name against a drifting projection list is a class of bug that shows up as a
/// `None` rather than as a type error.
///
/// Every `bigint` is cast `::text` and every `bytea` is `encode(…, 'base64')`,
/// which is the whole of this adapter's answer to "the endpoint renders
/// everything as JSON": a `bigint` would otherwise arrive as a string anyway and
/// a `bytea` as `\x…` hex at 100% expansion, where base64 costs 33%.
///
/// `tags` is `to_jsonb(tags)` and **not** the bare column, which is not a
/// preference. A `text[]` selected raw is rendered by the endpoint's driver from
/// Postgres' array literal, and it gets the empty case wrong: `{}` comes back as
/// `[""]` — a one-element array holding an empty string — where the correct
/// answer is `[]`. Measured, and it is the exact failure that turned
/// `read should succeed` into `StoredTag(Empty)` on nineteen rules of the first
/// live run, because every event with no tags decoded as an event with one
/// invalid tag. `to_jsonb` makes the server produce the JSON, so `{}` is `[]`
/// and an array element is a string because Postgres said so rather than because
/// a parser guessed.
const SELECTED_COLUMNS: &str = "position::text AS position, \
                                event_type, \
                                encode(data, 'base64') AS data, \
                                encode(metadata, 'base64') AS metadata, \
                                to_jsonb(tags) AS tags, \
                                encode(origin_store, 'base64') AS origin_store, \
                                origin_position::text AS origin_position, \
                                recorded_at::text AS recorded_at";

/// An event store over Neon's serverless `/sql` HTTP endpoint.
///
/// ```
/// use happenstance_core::EventStore;
/// use happenstance_neon::{NeonConfig, NeonEventStore, NullTransport};
///
/// // Binding the *bare* flavour, per the contract crate's guidance.
/// fn takes_a_store<S: EventStore>(_store: &S) {}
///
/// let store = NeonEventStore::new(NullTransport::new(), NeonConfig::default());
/// takes_a_store(&store);
/// ```
#[derive(Debug, Clone)]
pub struct NeonEventStore<T> {
    transport: T,
    config: NeonConfig,
}

impl<T> NeonEventStore<T> {
    /// The largest `data` payload this store accepts, in **bytes of
    /// [`Event::data`]** — not of an encoded row, and not of `data` and
    /// `metadata` together.
    ///
    /// An adapter policy rather than a server limit, and the arithmetic behind it
    /// is this adapter's own rather than borrowed. A payload travels base64, so
    /// it costs 4/3 of its length in the request body and again in any response
    /// that reads it back; 131,072 bytes is 174,764 characters each way, against
    /// [`MAX_RESPONSE_BYTES`](crate::MAX_RESPONSE_BYTES)'s 64 MiB. Twice VT-21's
    /// 65,536-byte floor, so
    /// `store_accepts_the_guaranteed_minimum_payload` has headroom rather than
    /// sitting exactly on the line.
    ///
    /// It is deliberately **not** the 1 MiB `happenstance-sqlite` and
    /// `happenstance-postgres` agree on. Those two are wire-efficient binary
    /// protocols with no per-request body to buffer; this one buffers the whole
    /// request and the whole response in memory as JSON at both ends, and a
    /// ceiling that ignored that would be a number copied rather than derived.
    pub const MAX_EVENT_DATA_LEN: usize = 131_072;

    /// The largest number of tags on one event this store accepts.
    ///
    /// Twice VT-22's floor of 64. Tags live in one `text[]` column, so a tag
    /// costs no extra row and no extra statement; the cost is the GIN index's,
    /// which builds one entry per element.
    pub const MAX_TAGS_PER_EVENT: usize = 128;

    /// The largest number of events this store accepts in one append.
    ///
    /// VT-24's floor exactly, and the one of the three where this adapter is
    /// genuinely tighter than its siblings — `happenstance-postgres` states 256.
    /// The batch is one JSON document held whole in memory at both ends and the
    /// response holds one row per event, so the honest ceiling is low and stated
    /// rather than high and discovered as a 413.
    pub const MAX_EVENTS_PER_BATCH: usize = 128;

    /// How many times a conditional append re-ran after a serialisation
    /// failure, until `0.9.0`. Nothing reads it.
    ///
    /// An append now takes locks instead of racing at `SERIALIZABLE`, so the
    /// endpoint answers once and nothing is sent again.
    #[deprecated(since = "0.9.0", note = "an append is no longer retried")]
    pub const SERIALISATION_ATTEMPTS: u32 = 8;

    /// Builds a store over `transport`.
    pub const fn new(transport: T, config: NeonConfig) -> Self {
        Self { transport, config }
    }

    /// The transport this store sends round trips through.
    pub const fn transport(&self) -> &T {
        &self.transport
    }

    /// The table names and limits this store was built with.
    pub const fn config(&self) -> &NeonConfig {
        &self.config
    }

    /// Refuses a batch that exceeds one of this store's stated ceilings.
    ///
    /// Checked **before** anything reaches the wire, so an over-limit batch costs
    /// no round trip and is reported as [`AppendError::ExceedsStoreLimit`] rather
    /// than as an HTTP failure. A sync runner has to tell "this will never fit
    /// here, park it" from "the endpoint 413'd, retry", and flattening the two
    /// destroys the distinction. Truncation is forbidden outright.
    fn check_ceilings<E>(events: &[Event]) -> Result<(), AppendError<NeonError<E>>> {
        Self::exceeded(events.len(), events).map_or(Ok(()), |(limit, len)| {
            Err(AppendError::ExceedsStoreLimit { limit, len })
        })
    }

    /// The first of this store's ceilings that a write of `len` events, or one
    /// of `events`, exceeds, with the magnitude that exceeded it.
    ///
    /// One policy for both write paths, checked in one order: the batch's
    /// length, then each event's data, then its tags.
    fn exceeded<'e>(
        len: usize,
        events: impl IntoIterator<Item = &'e Event>,
    ) -> Option<(StoreLimit, usize)> {
        if len > Self::MAX_EVENTS_PER_BATCH {
            return Some((StoreLimit::EventsPerBatch, len));
        }
        events.into_iter().find_map(|event| {
            if event.data().len() > Self::MAX_EVENT_DATA_LEN {
                Some((StoreLimit::EventDataLen, event.data().len()))
            } else if event.tags().len() > Self::MAX_TAGS_PER_EVENT {
                Some((StoreLimit::TagsPerEvent, event.tags().len()))
            } else {
                None
            }
        })
    }
}

/// The most events in one page of a read. Large enough that a replay is not a
/// round trip per event.
const PAGE_ROWS: usize = 1024;

/// The most bytes in one page, of a read or of write groups, before
/// [`page_bytes`](NeonEventStore::page_bytes) fits it to the response ceiling:
/// 8 MiB, as the Durable Object's page of groups is (#566, #665).
const PAGE_BYTES: usize = 8 * 1024 * 1024;

/// What one row adds to an answer whatever it holds: the names of its thirteen
/// columns, its identity, its numbers and the JSON around them, about 300
/// bytes. Counted because a page of many small events is mostly this, and
/// would pass a lowered response ceiling on it alone.
const ROW_BYTES: usize = 512;

/// What one event's payload, metadata, type and tags add to an answer: the
/// first two as stored, and the last two as the JSON they are answered in,
/// whose escapes can outweigh them. `octet_length` of a `bytea` reads the
/// length from its TOAST pointer, so no payload is read to be left out.
const EVENT_BYTES: &str = "octet_length(data) + coalesce(octet_length(metadata), 0) \
                           + octet_length(to_jsonb(event_type)::text) \
                           + octet_length(to_jsonb(tags)::text)";

impl<T> NeonEventStore<T> {
    /// The query for the visibility frontier, as `position`: that of the highest
    /// row all running transactions are newer than, or no row on an empty log.
    ///
    /// It walks the primary key down from the top and stops at the first settled
    /// row, so it costs the rows in flight and not the log. See the module
    /// documentation for what it costs a caller.
    fn ceiling(&self) -> String {
        format!(
            "SELECT position FROM {event} \
             WHERE {settled}(xmin, pg_current_snapshot()) \
             ORDER BY position DESC LIMIT 1",
            event = self.config.qualified_event(),
            settled = qualified_settled(&self.config),
        )
    }

    /// [`ceiling`](Self::ceiling) as an `AND`-able fragment.
    ///
    /// The subquery names no column of the query around it, so the planner runs
    /// it once per statement.
    fn frontier(&self) -> String {
        format!("position <= ({})", self.ceiling())
    }

    /// The bytes one page may answer, unless its first event or group alone is
    /// larger: [`PAGE_BYTES`], or half of a lower
    /// [`max_response_bytes`](crate::NeonConfig::max_response_bytes).
    ///
    /// A row counts as [`ROW_BYTES`] and [`EVENT_BYTES`]. Half, because the
    /// stored bytes are answered as base64 with escaped line breaks, 1.4 bytes
    /// for one.
    fn page_bytes(&self) -> usize {
        PAGE_BYTES.min(self.config.max_response_bytes.div_ceil(2))
    }
}

/// What a read's pages so far have fixed for the ones to come.
#[derive(Debug, Clone, Copy)]
struct Passed {
    /// The frontier the first page saw. No page looks above it.
    ceiling: i64,
    /// The last position handed out.
    last: i64,
}

impl<T: SqlTransport> NeonEventStore<T> {
    /// The single `SELECT` one page of a read compiles to: the first page, or
    /// the one after `passed`.
    ///
    /// One statement, because a page has nothing to be atomic with. ES-11's "fix
    /// the state no later than the first poll" is bought by the first page
    /// answering the frontier it saw, its ceiling, and every later page stopping
    /// there. That is enough only because nothing can appear at or below a
    /// frontier once it has been seen, which is ES-10.
    ///
    /// * `top` is the ceiling: the frontier on the first page, evaluated once,
    ///   and the answer to it on the others.
    /// * `page` is the next events that match, up to [`PAGE_ROWS`].
    /// * `sized` adds up their bytes in the order they are handed out, and what
    ///   passes [`page_bytes`](Self::page_bytes) is left to the next page. The
    ///   first event stays whatever its size, or the read would end at it.
    ///
    /// The answer names the ceiling only if it may not be the last: `page` was
    /// full, or its bytes cut it.
    fn read_request(
        &self,
        query: &Query,
        options: ReadOptions,
        passed: Option<Passed>,
    ) -> SqlRequest {
        let mut next = 1;
        let predicate = predicate(query, &mut next);

        let mut clauses = vec![predicate.sql().to_owned(), self.at_this_version()];

        // `from` and `to` are both **inclusive**, in both directions, and both
        // are range predicates over positions rather than index seeks: the
        // specification permits gaps, this adapter produces them, so a position
        // the caller names may not exist.
        //
        // Their roles do not swap with direction; their *position-order*
        // comparisons do. Copying the forward branch's `position <= to` into the
        // backward one is the bug ES-8's `Rejects:` describes, and it is correct
        // reading forwards — so only `read_to_under_backwards_bounds_the_older_end`
        // sees it.
        let (start_op, stop_op, past_op, order) = if options.backwards {
            ("<=", ">=", "<", "DESC")
        } else {
            (">=", "<=", ">", "ASC")
        };
        // Interpolated rather than bound, and the exception to this crate's
        // "every value is bound" rule is deliberate and narrow: these are `i64`s
        // formatted by Rust, so there is no string for an injection to live in,
        // and `happenstance-postgres/src/read_stream.rs` makes the same call at
        // the same three sites. A caller-supplied *string* never reaches SQL
        // this way.
        if let Some(from) = options.from {
            clauses.push(format!("position {start_op} {}", as_i64(from)));
        }
        if let Some(to) = options.to {
            clauses.push(format!("position {stop_op} {}", as_i64(to)));
        }
        let top = match passed {
            None => {
                clauses.push("position <= (SELECT position FROM top)".to_owned());
                self.ceiling()
            }
            // The numbers in both places, and not a second look at `top`: the
            // planner knows what a number leaves of the log.
            Some(Passed { ceiling, last }) => {
                clauses.push(format!("position <= {ceiling}"));
                clauses.push(format!("position {past_op} {last}"));
                format!("SELECT {ceiling}::bigint AS position")
            }
        };
        // `Some(0)` must emit `LIMIT 0` and read nothing. The statement ends with
        // the limit too, which changes no answer: it is where a test looks for it.
        let rows = options.limit.map_or(PAGE_ROWS, |left| left.min(PAGE_ROWS));

        // `ORDER BY {table}.position`, **qualified**, and the qualification is
        // load-bearing rather than tidy. Postgres resolves a bare name in
        // `ORDER BY` against the SELECT's OUTPUT columns first, and this SELECT
        // aliases `position::text AS position` — so `ORDER BY position` sorts the
        // *text*: 1, 10, 100, 101, …, 109, 11, 110. `WHERE` has no such rule and
        // was always right, which is why the bug survived every rule with fewer
        // than ten events and appeared at 128 as
        // `store_accepts_the_guaranteed_minimum_batch_size` returning the batch in
        // lexicographic order, and in the model family as
        // "positions must be strictly increasing, but 2 follows 10".
        let event_table = self.config.qualified_event();
        let sql = format!(
            "WITH top AS ({top}), \
             page AS (SELECT * FROM {event_table} WHERE {clauses} \
             ORDER BY {event_table}.position {order} LIMIT {rows}), \
             sized AS (SELECT *, count(*) OVER () AS matched, row_number() OVER so_far AS nth, \
             sum({ROW_BYTES} + {EVENT_BYTES}) OVER so_far AS through FROM page \
             WINDOW so_far AS (ORDER BY page.position {order} ROWS UNBOUNDED PRECEDING)) \
             SELECT {SELECTED_COLUMNS}, \
             (CASE WHEN matched = {rows} OR count(*) OVER () < matched \
             THEN (SELECT position FROM top) END)::text AS ceiling \
             FROM sized WHERE nth = 1 OR through <= {page_bytes} \
             ORDER BY sized.position {order} LIMIT {rows}",
            clauses = clauses.join(" AND "),
            page_bytes = self.page_bytes(),
        );

        // Marked read-only, which the endpoint honours only on the batch form and
        // which this is not. Stated anyway: it is true, it costs nothing, and
        // `SqlRequest::headers` is the one place that decides whether to send it.
        SqlRequest::single(SqlStatement::with_params(sql, predicate.into_params())).read_only()
    }

    /// The condition on its own, as `ProbeThenWriteStore` sends it first.
    ///
    /// That store exists to be wrong: this is one round trip in its own implicit
    /// transaction, with nothing connecting it to the append that follows.
    ///
    /// The guard's text reads its values as `$1[n]`, which the append function
    /// gives a type. Sent on its own the parameter has none, so it is cast here.
    #[cfg(test)]
    fn probe_request(&self, condition: &AppendCondition) -> SqlRequest {
        let guard = self.guard(condition);
        let sql = guard.sql.map_or_else(String::new, |sql| {
            format!(
                "SELECT ({}) ::text AS conflict",
                sql.replace("$1", "($1::text[])")
            )
        });
        SqlRequest::single(SqlStatement::with_params(sql, vec![guard.values.into()])).read_only()
    }

    /// A whole replication ingest batch as **one statement**: the write half of
    /// the one request [`ingest_request`](Self::ingest_request) sends.
    ///
    /// # What this is evidence of
    ///
    /// Since #108's part C it is sent: `event_store/ingest.rs` implements
    /// `happenstance-sync`'s ingest port over it, and the ingest family runs
    /// against it in CI's `live-neon` job. It shows that an adapter-owned write
    /// path can spell one ingest batch as one round trip on a store with no
    /// connection, no interactive transaction and no cursor. That is SY-14's
    /// non-foreclosure evidence for VT-10: a write path grown in the contract
    /// crate would be one call per row or per group, and could not have reached
    /// for a data-modifying CTE. SY-14's measurement stays phase 13's.
    ///
    /// The test that holds the shape is an adapter unit test counting
    /// statements, not a conformance rule. CF-33 forbids operation counts in the
    /// suite, where they would bind every adapter to this one's transport; it
    /// says nothing about an adapter checking its own request shape.
    ///
    /// Behind the `sync` feature, because the trait it serves lives in
    /// `happenstance-sync`, which this crate depends on only under it. Until
    /// #108 part E published that crate, the gate was `cfg(test)`.
    ///
    /// # The shape
    ///
    /// Both inserts are [`insert_sql::insert`], the one an append goes through,
    /// fed by the same [`insert_sql::unpacked`] and [`insert_sql::numbered`].
    /// What is ingest-only is the foreign origin triple, the conflict clause, the
    /// group gating and the counts. The positions were drawn by the statement
    /// before, the foreign rows' first and the compensation's after them.
    ///
    /// `$1` is every foreign row, `$2` every compensation row, each tagged with
    /// its group's index (see [`encode_ingest`]). Nine CTEs and a `SELECT`:
    ///
    /// - `own` is this store's identity, read from the meta row inside the
    ///   statement that stamps the compensation with it.
    /// - `f`/`fp` unpack the foreign rows and number the drawn positions, paired
    ///   exactly as an append pairs them, because they are the same two
    ///   builders.
    /// - `ins` writes them with the origin **the peer sent** and skips any whose
    ///   pair this store already holds. The `ON CONFLICT` target restates the
    ///   partial unique index's columns and predicate verbatim — Postgres infers a
    ///   partial index only when the predicate implies the index's own — and it is
    ///   the store's uniqueness doing the dedupe, inside the write, which VT-8
    ///   requires; no membership probe precedes it. A skipped row still burned the
    ///   position it drew, and the gap that leaves is one the specification
    ///   permits. Its rows are `f` less every row whose pair the removal record
    ///   holds (SY-40, ADR-0110), an anti-join on the record's primary key read
    ///   under the request's `SHARE` lock on it, so a removed event is a skip
    ///   counted as one and never lands again. A `LEFT JOIN`, not `NOT EXISTS`:
    ///   that is an append condition's spelling, and the record is not the log.
    /// - `won` is the groups at least one of whose rows `ins` returned, by
    ///   position rather than by origin pair, so a foreign event repeated across
    ///   two groups gates only the group whose copy landed.
    /// - `claimed` is the foreign rows that **landed** claiming `own`, read from
    ///   `ins`'s own `RETURNING` and nothing else (SY-38, ADR-0098 item 2: the
    ///   write decides, never a lookup ahead of it). A claim this store did not
    ///   hold lands; one it held is skipped. A claim on a row another
    ///   transaction committed during the call is neither: at `REPEATABLE READ`
    ///   the server refuses that conflict with `40001`.
    /// - `c` is the compensation of those groups only (SY-11), renumbered so its
    ///   `ord` is dense again, and empty when anything was claimed, because that
    ///   call is about to be refused. `comp` writes it in the same statement and
    ///   so the same transaction as the losing event (SY-2), with
    ///   [`insert_sql::local_origin`]: an append's stamp, not a copy of it. `c`
    ///   reads `won`, a `DISTINCT` over all of `ins`, so every foreign row has
    ///   met the origin index before the first compensation row is written, and a
    ///   claim on a position a compensation would take lands rather than hiding
    ///   behind it. `c` is empty, too, when `own` is: the stamp reads the meta
    ///   row, and a compensation with no row to read would commit with a NULL
    ///   origin that no read can turn back into an event (ADR-0086).
    /// - `diverged` is the skipped rows whose content differs from the event
    ///   that kept the identity (SY-42), by 1-based index in `$1`. It decides
    ///   nothing: no other CTE reads it.
    ///
    /// The final `SELECT` reports the three counts and the `diverged` indexes
    /// `Ingested` carries, and leaves two **transaction-local** settings the
    /// request's next statement reads:
    /// the first landed claim's 1-based index in `$1` (or nothing), and whether
    /// `own` was empty. The next statement refuses the whole call on either,
    /// so the gate on `c` is a second line rather than the only one: a store
    /// with no identity row lands neither half of an ingest. Every row takes a
    /// provisional `write_group` the last statement replaces (#420).
    ///
    /// No ceiling is checked here, which is what lets the size test build 1,000
    /// rows: the port checks the whole call before it builds this.
    ///
    /// # Errors
    ///
    /// [`NeonError::OriginPositionOutOfRange`] if a foreign row's origin position
    /// does not fit the `bigint` column; see [`encode_ingest`].
    #[cfg(feature = "sync")]
    fn ingest_statement<E>(
        &self,
        groups: &[happenstance_sync::IngestGroup<'_>],
    ) -> Result<SqlStatement, NeonError<E>> {
        let (foreign, compensation) = encode_ingest(groups)?;
        let params = vec![
            serde_json::Value::String(foreign),
            serde_json::Value::String(compensation),
        ];

        let drawn = format!("current_setting('{}')::bigint[]", ingest::DRAWN_GUC);

        // `own` aliases the meta table rather than repeating
        // `local_origin`'s text: that subquery is the compensation's stamp, and
        // `ingest_carries_foreign_origin_and_stamps_compensation_like_append`
        // counts it to prove the foreign insert does not stamp. This is a read
        // to compare against, under the same snapshot, so it is the same value.
        //
        // `c`'s gate is `(SELECT count(*) FROM claimed) = 0` rather than
        // `NOT EXISTS`, which is how this adapter spells an append condition's
        // guard: the shape test forbids that text in an ingest (SY-1), and a
        // gate spelled the same way would be indistinguishable from a guard.
        let sql = format!(
            "WITH own AS (SELECT m.v FROM {meta} AS m WHERE {version} AND m.k = 'store_id'), \
             f AS ({f}), \
             fp AS ({fp}), \
             ins AS ({ins}), \
             won AS (SELECT DISTINCT f.grp FROM ins JOIN fp USING (position) JOIN f USING (ord)), \
             claimed AS (SELECT f.ord FROM ins JOIN fp USING (position) JOIN f USING (ord) \
             WHERE f.origin_store = (SELECT v FROM own)), \
             c AS (SELECT row_number() OVER (ORDER BY u.ord) AS ord, \
             u.event_type, u.data, u.metadata, u.tags, u.grp FROM ({u}) u \
             WHERE u.grp IN (SELECT grp FROM won) AND (SELECT count(*) FROM claimed) = 0 \
             AND EXISTS (SELECT 1 FROM own)), \
             comp AS ({comp}), \
             diverged AS ({diverged}) \
             SELECT (SELECT count(*) FROM ins)::text AS appended, \
             coalesce((SELECT string_agg(ord::text, ',' ORDER BY ord) FROM diverged), '') \
             AS diverged, \
             (jsonb_array_length($1::jsonb) - (SELECT count(*) FROM ins))::text AS skipped, \
             (SELECT count(*) FROM comp)::text AS compensated, \
             set_config('{guc}', coalesce((SELECT min(ord) FROM claimed)::text, ''), true) \
             AS unheld, \
             set_config('{unidentified}', \
             CASE WHEN EXISTS (SELECT 1 FROM own) THEN '' ELSE 'absent' END, true) \
             AS unidentified",
            meta = self.config.qualified_meta(),
            version = self.at_this_version(),
            guc = ingest::UNHELD_GUC,
            unidentified = ingest::UNIDENTIFIED_GUC,
            f = insert_sql::unpacked(
                "$1::jsonb",
                ", (e->>'k')::bigint AS grp, decode(e->>'s', 'base64') AS origin_store, \
                 (e->>'p')::bigint AS origin_position, (e->>'r')::bigint AS recorded_at",
            ),
            fp = insert_sql::numbered(&drawn, "0"),
            ins = insert_sql::insert(
                &self.config,
                &format!(
                    "SELECT f.* FROM f LEFT JOIN {removed} AS r \
                     ON r.origin_store = f.origin_store AND r.origin_position = f.origin_position \
                     WHERE r.origin_store IS NULL",
                    removed = crate::migration::qualified_removed(&self.config),
                ),
                "SELECT * FROM fp",
                write_group::FOREIGN_ORIGIN,
                " ON CONFLICT (origin_store, origin_position) \
                 WHERE origin_store IS NOT NULL AND origin_position IS NOT NULL DO NOTHING \
                 RETURNING position",
            ),
            u = insert_sql::unpacked("$2::jsonb", ", (e->>'k')::bigint AS grp"),
            comp = insert_sql::insert(
                &self.config,
                "SELECT * FROM c",
                &insert_sql::numbered(&drawn, "jsonb_array_length($1::jsonb)"),
                &self.compensation_origin(),
                " RETURNING position",
            ),
            diverged = ingest::reuse::diverged_rows(&self.config.qualified_event()),
        );
        Ok(SqlStatement::with_params(sql, params))
    }

    /// The ingest batch as the one request that carries it: **one round trip of
    /// six statements** at `REPEATABLE READ`: the three of
    /// [`opening`](ingest::opening), then
    /// [`ingest_statement`](Self::ingest_statement), the constant refusal, and
    /// the `write_group` stamp.
    ///
    /// The removal record's `SHARE` lock (SY-40) comes first and takes no
    /// snapshot, being a utility statement, so the transaction's snapshot is the
    /// next statement's, taken once the lock is granted: it sees every removal
    /// committed before the call could proceed, and no removal commits while it
    /// runs (D-8). That statement takes the locks an append condition waits for
    /// and draws the positions, and the `SAVEPOINT` after it is what puts a
    /// newer id than the draw on every row (ES-10). It is never released, and
    /// the stamp has to stay inside it, because an `UPDATE` stamps a row again.
    ///
    /// A single statement cannot refuse after writing (SY-38): only an error undoes what
    /// `ins` wrote, and the refusal raises one, carrying the claim's index, when the write
    /// left it. The stamp (#420) reads what `ins` wrote, after the refusal so a refused
    /// call stamps nothing. One `BEGIN`/`COMMIT` holds all six; no provisional tag outlives it.
    ///
    /// `REPEATABLE READ`, fixed, rather than the store's configured level. It is
    /// the lowest at which `ON CONFLICT DO NOTHING` meeting a row committed by a
    /// transaction this snapshot cannot see raises `40001` instead of skipping,
    /// so a claim on a row committed during the call is never mistaken for a
    /// held one. `SERIALIZABLE` would add predicate locks to a write that
    /// evaluates no condition (SY-1), and a configured `READ COMMITTED` would
    /// reopen the hole. The endpoint honours the level only on two or more
    /// statements, which this is.
    #[cfg(feature = "sync")]
    fn ingest_request<E>(
        &self,
        groups: &[happenstance_sync::IngestGroup<'_>],
    ) -> Result<SqlRequest, NeonError<E>> {
        let write = self.ingest_statement(groups)?;
        let stamp = self.stamp_statement(groups)?;
        let mut statements = Vec::from(ingest::opening(&self.config, groups));
        statements.extend([write, ingest::refusal_statement(), stamp]);
        Ok(SqlRequest::batch(
            statements,
            crate::IsolationLevel::RepeatableRead,
        ))
    }
}

impl<T: SqlTransport> EventStore for NeonEventStore<T> {
    type Error = NeonError<T::Error>;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> {
        NeonReadStream::unsent(self, query, options)
    }

    /// Appends a batch and returns the position of its last event.
    ///
    /// # What `Ok(P)` does and does not promise
    ///
    /// The batch is committed at positions ending at *P*, and the condition held
    /// when evaluated. **Read-your-own-writes is not promised**: the next
    /// [`head`](EventStore::head) may trail *P*, as the visibility frontier trails
    /// assigned positions — by sub-milliseconds, a margin and not a guarantee.
    ///
    /// # Ordering against reads (ES-11)
    ///
    /// It waits for [`SqlTransport::reads_settled`] before it sends, so no write
    /// leaves while a read this transport sent earlier is unanswered: up to one
    /// read round trip when one is in flight, and nothing otherwise.
    ///
    /// # What it waits for on the server
    ///
    /// A conditional append waits for every uncommitted write that carries a type
    /// or tag its condition names, and such a write waits for it. Two appends
    /// without a condition never wait for each other. The wait is bounded by the
    /// server's `lock_timeout`, which is off by default: set it on the role to
    /// have a long one answered as [`AppendError::Busy`].
    ///
    /// # Errors
    ///
    /// [`AppendError::NoEvents`] for an empty batch, refused before the condition
    /// is evaluated; [`AppendError::ExceedsStoreLimit`] for a batch over one of
    /// this store's stated ceilings, refused before anything reaches the wire;
    /// [`AppendError::ConditionViolated`] when the condition found a matching
    /// event, which is not an adapter failure; [`AppendError::Busy`] when the
    /// server's `lock_timeout` ran out (`55P03`), which it answers after aborting
    /// the append whole, so nothing was written; and [`AppendError::Store`] for
    /// anything else the transport or the endpoint reports — a round trip that got
    /// no answer included, because it may have committed.
    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        // ES-18: refused before the condition is evaluated, never an expensive no-op.
        if events.is_empty() {
            return Err(AppendError::NoEvents);
        }
        Self::check_ceilings(events)?;
        // ES-11.
        self.transport.reads_settled().await;

        match self.append_once(events, condition).await {
            Ok(AppendOutcome::Appended(position)) => Ok(position),
            Ok(AppendOutcome::Conflict(position)) => Err(AppendError::ConditionViolated(
                ConditionViolated::at(position),
            )),
            // Only an answer can be `Busy`: a round trip that got none may have
            // committed, whatever cut it short.
            Err(NeonError::Sql(sql)) if writer::is_busy(&sql) => {
                Err(AppendError::Busy(NeonError::Sql(sql)))
            }
            Err(error) => Err(AppendError::Store(error)),
        }
    }

    /// The highest position beneath this store's **visibility frontier**, or
    /// `None` when nothing is visible yet.
    ///
    /// # What a frontier is, and why it is not `max(position)`
    ///
    /// A head is a promise that nothing at or below it will appear later
    /// (ES-10). `max(position)` cannot make that promise: `nextval()` allocates
    /// outside the transaction, so the highest position assigned can name a row
    /// whose predecessors are still in flight. This reports instead the highest
    /// row whose writer took its positions before every transaction now running,
    /// so nothing beneath it can still appear.
    ///
    /// The frontier legitimately **trails** the position
    /// [`append`](EventStore::append) just returned; ES-30's
    /// `head_is_the_highest_visible_position` asserts a *bound* rather than an
    /// equality precisely to admit that.
    ///
    /// # Errors
    ///
    /// The adapter's error if the round trip fails, or if a stored position
    /// cannot be decoded — which is a corrupt store and is deliberately not
    /// spelled the same way as an empty one.
    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        let sql = format!(
            "SELECT max(position)::text AS head FROM {} WHERE {} AND {}",
            self.config.qualified_event(),
            self.frontier(),
            self.at_this_version()
        );
        let response = self
            .transport
            .round_trip(SqlRequest::single(SqlStatement::new(sql)).read_only())
            .await
            .map_err(NeonError::Transport)?;
        let body = decode_body::<T::Error>(&response, self.config.max_response_bytes)?;
        let result = first_result_set::<T::Error>(&body)?;

        // `transpose`, not `and_then`: a stored value that fails to decode is a
        // corrupt store and must not be spelled the same way as an empty one.
        result.text(0, "head").map(position_from_text).transpose()
    }

    /// Whether this store holds the event `id` names.
    ///
    /// # Held, not visible: ES-41's reading, settled by ADR-0095
    ///
    /// This asks whether the store *holds* an event, and under the frontier
    /// mechanism that is a different question from whether `read` would yield it:
    /// a committed row above the frontier is held but invisible. **This method
    /// answers `true` for a held-but-invisible row** — it does not carry the
    /// frontier predicate — which is the reading ES-41 requires. It agrees with
    /// the append condition, which ES-25 evaluates over what the store holds, and
    /// with VT-8's uniqueness on the origin pair; it briefly disagrees with `read`,
    /// and that disagreement resolves itself as the frontier advances.
    ///
    /// `contains_event_id_reports_a_held_row_above_the_frontier` is the rule that
    /// checks it, against a row this crate's fixture lifts above any frontier.
    ///
    /// # Errors
    ///
    /// The adapter's error if the round trip fails or the answer does not have
    /// the shape this adapter asked for.
    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        // `CASE`, not `AND`: Postgres may settle an `AND` on the absent row
        // alone and never check the version.
        let sql = format!(
            "SELECT (CASE WHEN {} THEN EXISTS (SELECT 1 FROM {} \
             WHERE origin_store = decode($1, 'base64') \
             AND origin_position = $2::bigint) END)::text AS found",
            self.at_this_version(),
            self.config.qualified_event()
        );
        let params = vec![
            serde_json::Value::String(BASE64.encode(id.store().to_bytes())),
            serde_json::Value::String(as_i64(id.position()).to_string()),
        ];
        let response = self
            .transport
            .round_trip(SqlRequest::single(SqlStatement::with_params(sql, params)).read_only())
            .await
            .map_err(NeonError::Transport)?;
        let body = decode_body::<T::Error>(&response, self.config.max_response_bytes)?;
        let result = first_result_set::<T::Error>(&body)?;
        Ok(result.text(0, "found") == Some("true"))
    }
}

/// What an append's answer says.
#[derive(Debug)]
enum AppendOutcome {
    /// Every event landed; this is the last position assigned.
    Appended(SequencePosition),
    /// The condition matched at this position. Nothing was drawn or written.
    Conflict(SequencePosition),
}

/// Encodes the whole batch as the one `jsonb` document the `INSERT` unpacks.
///
/// The keys are one character each, and that is arithmetic rather than golf: the
/// batch ceiling is 128 events, so `"event_type"`/`"metadata"`/`"tags"` against
/// `t`/`m`/`g` is around three kilobytes of key names per request that carry no
/// information. The `INSERT` names them in exactly one place.
fn encode_batch(events: &[Event]) -> String {
    let array: Vec<serde_json::Value> = events
        .iter()
        .map(|event| serde_json::Value::Object(event_fields(event)))
        .collect();
    serde_json::Value::Array(array).to_string()
}

/// One event's four keys, as both the append and the ingest encoder write them.
///
/// A `Map` rather than a `json!` object so the ingest encoder can add its own
/// keys by `insert`. Indexing a `serde_json::Value` mutably would do the same in
/// fewer characters, and panics when the value is not an object — a panic path
/// this type rules out rather than argues away.
fn event_fields(event: &Event) -> serde_json::Map<String, serde_json::Value> {
    let mut fields = serde_json::Map::new();
    fields.insert("t".into(), event.event_type().as_str().into());
    fields.insert("d".into(), BASE64.encode(event.data()).into());
    fields.insert(
        "m".into(),
        event.metadata().map(|bytes| BASE64.encode(bytes)).into(),
    );
    fields.insert(
        "g".into(),
        event
            .tags()
            .iter()
            .map(Tag::as_str)
            .collect::<Vec<_>>()
            .into(),
    );
    fields
}

/// Encodes an ingest batch as the two `jsonb` documents its statement unpacks.
///
/// Both carry `k`, the group's index in the slice, which is the only thing that
/// ties a compensation row to the foreign rows whose landing it is gated on.
/// Foreign rows add `s`, `p` and `r` — origin store, origin position and origin
/// time — which is exactly what an append mints server-side and an ingest must
/// carry through unchanged.
///
/// # Errors
///
/// [`NeonError::OriginPositionOutOfRange`] for an origin position above
/// `i64::MAX`. [`as_i64`] saturates, which is harmless for a query bound and is
/// not here: a second such event from the same origin would meet the first
/// under the unique index and be counted as a re-delivery, which is the silent
/// drop the conflict clause's target exists to rule out. On this path a
/// position is half an identity, so one the column cannot hold is refused
/// before anything is sent.
#[cfg(feature = "sync")]
fn encode_ingest<E>(
    groups: &[happenstance_sync::IngestGroup<'_>],
) -> Result<(String, String), NeonError<E>> {
    let mut foreign = Vec::new();
    let mut compensation = Vec::new();
    for (group, rows) in groups.iter().enumerate() {
        for row in rows.events {
            let position = row.id.position().get();
            let origin_position = i64::try_from(position)
                .map_err(|_| NeonError::OriginPositionOutOfRange { position })?;
            let mut fields = event_fields(&row.event);
            fields.insert("k".into(), group.into());
            fields.insert("s".into(), BASE64.encode(row.id.store().to_bytes()).into());
            fields.insert("p".into(), origin_position.into());
            fields.insert("r".into(), row.recorded_at.as_millis().into());
            foreign.push(serde_json::Value::Object(fields));
        }
        for event in rows.compensation {
            let mut fields = event_fields(event);
            fields.insert("k".into(), group.into());
            compensation.push(serde_json::Value::Object(fields));
        }
    }
    Ok((
        serde_json::Value::Array(foreign).to_string(),
        serde_json::Value::Array(compensation).to_string(),
    ))
}

/// Reads a response, in the order the failures actually happen.
///
/// Size first, because a body over the ceiling is refused without being parsed;
/// then status, because the endpoint puts SQL errors in a 4xx body and they must
/// arrive structurally rather than as a string; then the shape.
fn decode_body<E>(
    response: &HttpResponse,
    max_response_bytes: usize,
) -> Result<ResponseBody, NeonError<E>> {
    if response.body.len() > max_response_bytes {
        return Err(NeonError::ResponseTooLarge {
            bytes: response.body.len(),
            limit: max_response_bytes,
        });
    }
    if !response.is_success() {
        return Err(sql_error(response));
    }
    ResponseBody::parse(&response.body).map_err(NeonError::MalformedResponse)
}

/// A non-2xx body as the richest error it can be read as.
///
/// A failing statement fails the **whole** batch and answers with a single
/// top-level error object — not a partial `results` array — so there is exactly
/// one shape to try here. When it does not parse, the status and a truncated body
/// are all there is, and saying so is better than inventing a SQLSTATE.
fn sql_error<E>(response: &HttpResponse) -> NeonError<E> {
    serde_json::from_slice::<crate::error::NeonSqlError>(&response.body).map_or_else(
        |_| NeonError::Http {
            status: response.status,
            body: String::from_utf8_lossy(&response.body)
                .chars()
                .take(512)
                .collect::<String>()
                .into(),
        },
        schema::sql_error,
    )
}

/// The first result set, or the shape complaint.
fn first_result_set<E>(body: &ResponseBody) -> Result<&ResultSet, NeonError<E>> {
    body.result_sets()
        .first()
        .ok_or(NeonError::MissingColumn { column: "results" })
}

/// Turns the endpoint's answer into an outcome, in the order the append function
/// gave up in.
///
/// The answer is the **last** result set: the append is the whole of a
/// single-statement request, and the second of the batch `append_once` falls
/// back to.
///
/// A missing identity comes first and is its own error (#104): nothing was
/// written, and a caller told `Conflict` would re-decide and retry an append
/// that can never succeed.
fn decode_append_response<E>(
    response: &HttpResponse,
    max_response_bytes: usize,
) -> Result<AppendOutcome, NeonError<E>> {
    let body = decode_body::<E>(response, max_response_bytes)?;
    let answer = body
        .result_sets()
        .last()
        .ok_or(NeonError::MissingColumn { column: "results" })?;

    match answer.text(0, "identified") {
        Some("true") => {}
        Some(_) => return Err(NeonError::MissingIdentity),
        None => {
            return Err(NeonError::MissingColumn {
                column: "identified",
            });
        }
    }
    if let Some(conflict) = answer.text(0, "violated") {
        return position_from_text(conflict).map(AppendOutcome::Conflict);
    }
    answer
        .text(0, "last")
        .ok_or(NeonError::MissingColumn { column: "last" })
        .and_then(position_from_text)
        .map(AppendOutcome::Appended)
}

/// One page's events, and what they fix for the next page if there may be one.
fn decode_read_response<E>(
    response: &HttpResponse,
    max_response_bytes: usize,
) -> Result<(Vec<SequencedEvent>, Option<Passed>), NeonError<E>> {
    let body = decode_body::<E>(response, max_response_bytes)?;
    let set = first_result_set::<E>(&body)?;
    let events = set
        .rows
        .iter()
        .map(decode_row)
        .collect::<Result<Vec<_>, _>>()?;
    let ceiling = set
        .text(0, "ceiling")
        .map(position_from_text::<E>)
        .transpose()?;
    let passed = ceiling.zip(events.last()).map(|(ceiling, last)| Passed {
        ceiling: as_i64(ceiling),
        last: as_i64(last.position),
    });
    Ok((events, passed))
}

/// Turns one row into a contract event.
///
/// Every failure here is a **stored** value that no longer satisfies a contract
/// type — a `bigint` position that is zero or negative against a `NonZeroU64`, a
/// `text` event type or tag carrying something validation now rejects. Each gets
/// a named variant rather than a panic, because the alternative to a variant is a
/// panic in a library.
fn decode_row<E>(row: &serde_json::Value) -> Result<SequencedEvent, NeonError<E>> {
    let text = |column: &'static str| -> Result<&str, NeonError<E>> {
        row.get(column)
            .and_then(serde_json::Value::as_str)
            .ok_or(NeonError::MissingColumn { column })
    };
    let optional =
        |column: &str| -> Option<&str> { row.get(column).and_then(serde_json::Value::as_str) };

    let position = position_from_text(text("position")?)?;
    let data = decode_base64(text("data")?)?;

    let mut event = Event::new(text("event_type")?, data).map_err(NeonError::StoredEventType)?;

    let stored_tags = row
        .get("tags")
        .and_then(serde_json::Value::as_array)
        .ok_or(NeonError::MissingColumn { column: "tags" })?;
    if !stored_tags.is_empty() {
        let tags = stored_tags
            .iter()
            .map(|tag| Tag::new(tag.as_str().unwrap_or_default()).map_err(NeonError::StoredTag))
            .collect::<Result<Tags, _>>()?;
        event = event.with_tags(tags);
    }

    // `None` and `Some(empty)` are different values and a conformance rule says
    // so, which is why this is a `map` over the option rather than an
    // `unwrap_or_default`.
    if let Some(metadata) = optional("metadata") {
        event = event.with_metadata(decode_base64(metadata)?);
    }

    // The identity columns are nullable, because a replication ingest may hold
    // rows minted elsewhere. A row this store wrote always has both.
    let id = match (optional("origin_store"), optional("origin_position")) {
        (Some(store), Some(origin)) => {
            let decoded = decode_base64(store)?;
            let bytes: [u8; 16] = decoded
                .as_slice()
                .try_into()
                .map_err(|_| NeonError::MalformedIdentity { len: decoded.len() })?;
            EventId::new(StoreId::from_bytes(bytes), position_from_text(origin)?)
        }
        _ => {
            return Err(NeonError::UnstampedEvent {
                position: position.get(),
            });
        }
    };

    let recorded_at =
        RecordedAt::from_millis(text("recorded_at")?.parse::<i64>().map_err(|_| {
            NeonError::MissingColumn {
                column: "recorded_at",
            }
        })?);
    Ok(SequencedEvent::new(position, id, recorded_at, event))
}

/// A `bytea` column, which every `SELECT` here asks for as base64.
fn decode_base64<E>(value: &str) -> Result<Vec<u8>, NeonError<E>> {
    // Postgres' `encode(…, 'base64')` wraps at 76 characters, so the newlines are
    // expected rather than a corruption. The permissive engine is the one that
    // ignores them.
    BASE64
        .decode(value.replace(['\n', '\r'], ""))
        .map_err(|_| NeonError::MalformedPayload)
}

/// Decodes a stored `bigint` — which arrives as a JSON string — into a
/// [`SequencePosition`].
fn position_from_text<E>(stored: &str) -> Result<SequencePosition, NeonError<E>> {
    let value: i64 = stored.parse().map_err(|_| NeonError::InvalidPosition {
        // A value that is not an integer at all is reported as the one thing
        // `InvalidPosition` can carry. It is unreachable through a `::text` cast
        // of a `bigint` column and is not worth a variant of its own.
        value: 0,
    })?;
    u64::try_from(value)
        .ok()
        .and_then(SequencePosition::new)
        .ok_or(NeonError::InvalidPosition { value })
}

/// A position as the `bigint` the schema stores.
fn as_i64(position: SequencePosition) -> i64 {
    i64::try_from(position.get()).unwrap_or(i64::MAX)
}

/// The read stream: a run of round trips, each a page being drained.
///
/// # What a page is
///
/// Neon's `/sql` endpoint has no cursor: a response is one JSON document, capped
/// at [`MAX_RESPONSE_BYTES`](crate::transport::MAX_RESPONSE_BYTES), and it either
/// arrives whole or fails with [`NeonError::ResponseTooLarge`]. So a read is a
/// run of statements, each answering at most 1,024 events and 8 MiB of them, or
/// half of a lower
/// [`max_response_bytes`](crate::NeonConfig::max_response_bytes). A long replay
/// therefore holds one page and never the log, and pays a round trip per page.
/// Until `0.9.0` a read was one statement, and a log over the cap could not be
/// read at all without a limit (#601).
///
/// One thing can still fail as too large: a single event whose own answer
/// passes `max_response_bytes`, because a page always holds at least one.
///
/// The stream is **lazy**. `read` is not `async`, so
/// nothing is sent when it is called; a page's request sits unsent in the state
/// machine below until a `poll_next` needs it. That is load-bearing on `wasm32`,
/// where issuing a `fetch` outside a polled future is not merely wasteful but
/// happens off the event loop the runtime owns.
///
/// # ES-11: the ceiling, and what the transport's fence buys
///
/// ES-11 has two halves here, and both are bought. The first is that the pages
/// answer one state. **The first page's statement answers the frontier it saw,
/// and every later page stops there**, so a read does not grow under the
/// caller's feet. Nothing can appear beneath a frontier once it has been seen,
/// which is what lets separate statements agree. An event **removed** outside
/// the port while a read is under way (ADR-0028) is missing from a page not yet
/// asked for.
///
/// The other half is that the snapshot the endpoint takes precedes an `append`
/// this caller issues immediately afterwards. The request is dispatched at the
/// first poll, the earliest the port permits, and on its own it is one of two
/// independent requests to a proxy that hands each to whichever backend it
/// likes: no session, no queue and no protocol ordering between them.
///
/// So the order is bought at the transport instead. A conforming
/// [`SqlTransport`] registers this read when the first poll dispatches it and
/// settles it when the endpoint answers, and
/// [`append`](EventStore::append) waits on
/// [`SqlTransport::reads_settled`] before it sends anything. An answer follows
/// the statement's execution, so the snapshot precedes the write: an order the
/// endpoint honours, which ADR-0061 requires and spawn order alone never gave.
///
/// The release is driven by the transport, never by polling this stream — a
/// stream polled once and set aside does not hold an append back forever. An
/// unpolled stream has dispatched nothing and costs an append nothing.
///
/// Without the fence the race was observed: over the conformance transport
/// `read_result_is_stable_under_concurrent_append` failed **intermittently**,
/// always with the read seeing an event appended after it was issued. ADR-0087
/// records the live sweep that measured the race with the fence and without it,
/// and the rate it found; the fence is what this crate ships since `0.4.0`.
///
/// The ordering domain is one transport value: reads and appends through
/// clones of one transport are ordered, and those through independent
/// transports are **not** — a stated limit of this store's ES-11 claim, which
/// no rule can observe through the port. ADR-0087 records the claim as met for
/// operations that share one transport, and stated as such.
pub struct NeonReadStream<'a, T: SqlTransport> {
    /// The store whose pages these are, for its transport and its names.
    store: &'a NeonEventStore<T>,
    query: Query,
    /// As the caller gave them, but for `limit`, which is what is left of it.
    options: ReadOptions,
    state: ReadState<'a, T>,
}

/// Where in its current page a [`NeonReadStream`] is.
enum ReadState<'a, T: SqlTransport> {
    /// The next page has not been asked for. `None` before the first.
    Unsent(Option<Passed>),
    /// A page's round trip is in flight.
    ///
    /// Boxed because the future is `<T as SqlTransport>::round_trip`'s opaque
    /// return type, which has no name and so cannot be a struct field.
    /// `dyn Future + 'a` with **no** `Send` — that is the bound a `JsFuture` can
    /// meet.
    InFlight(Pin<Box<dyn Future<Output = Result<HttpResponse, T::Error>> + 'a>>),
    /// One page, in memory, being handed out one event at a time.
    Draining {
        events: std::vec::IntoIter<SequencedEvent>,
        /// Where the next page begins, if there may be one.
        next: Option<Passed>,
    },
    /// Terminal.
    Done,
}

impl<'a, T: SqlTransport> NeonReadStream<'a, T> {
    /// A stream that has not asked for its first page yet.
    fn unsent(store: &'a NeonEventStore<T>, query: &Query, options: ReadOptions) -> Self {
        Self {
            store,
            query: query.clone(),
            options,
            state: ReadState::Unsent(None),
        }
    }

    /// Takes one page in: its events to hand out, and what is left of the limit.
    ///
    /// The ceiling on a response is the store's
    /// [`max_response_bytes`](crate::NeonConfig::max_response_bytes) and not the
    /// constant it defaults to, so that a caller who lowers it is obeyed.
    fn begin_page(&mut self, response: &HttpResponse) -> Result<(), NeonError<T::Error>> {
        let (events, next) = decode_read_response(response, self.store.config.max_response_bytes)?;
        self.options.limit = self
            .options
            .limit
            .map(|left| left.saturating_sub(events.len()));
        self.state = ReadState::Draining {
            events: events.into_iter(),
            next: next.filter(|_| self.options.limit != Some(0)),
        };
        Ok(())
    }
}

impl<T: SqlTransport> core::fmt::Debug for NeonReadStream<'_, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let state = match self.state {
            ReadState::Unsent(_) => "unsent",
            ReadState::InFlight(_) => "in flight",
            ReadState::Draining { .. } => "draining",
            ReadState::Done => "done",
        };
        f.debug_struct("NeonReadStream")
            .field("state", &state)
            .field("max_response_bytes", &self.store.config.max_response_bytes)
            .finish()
    }
}

impl<T: SqlTransport> Stream for NeonReadStream<'_, T> {
    type Item = Result<SequencedEvent, NeonError<T::Error>>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        // Every field is `Unpin` — a `Pin<Box<_>>`, a shared reference and a
        // `vec::IntoIter` — so the pin projection is the trivial one and the
        // state machine below can move states around freely.
        let this = self.get_mut();

        loop {
            match core::mem::replace(&mut this.state, ReadState::Done) {
                ReadState::Unsent(passed) => {
                    let store = this.store;
                    let request = store.read_request(&this.query, this.options, passed);
                    this.state = ReadState::InFlight(Box::pin(store.transport.round_trip(request)));
                }
                ReadState::InFlight(mut in_flight) => match in_flight.as_mut().poll(cx) {
                    Poll::Pending => {
                        this.state = ReadState::InFlight(in_flight);
                        return Poll::Pending;
                    }
                    Poll::Ready(Err(err)) => {
                        return Poll::Ready(Some(Err(NeonError::Transport(err))));
                    }
                    Poll::Ready(Ok(response)) => {
                        if let Err(err) = this.begin_page(&response) {
                            return Poll::Ready(Some(Err(err)));
                        }
                    }
                },
                ReadState::Draining { mut events, next } => match events.next() {
                    Some(event) => {
                        this.state = ReadState::Draining { events, next };
                        return Poll::Ready(Some(Ok(event)));
                    }
                    None => {
                        this.state =
                            next.map_or(ReadState::Done, |passed| ReadState::Unsent(Some(passed)));
                    }
                },
                ReadState::Done => return Poll::Ready(None),
            }
        }
    }
}

/// The named attempt: an `append` that **probes and writes in two round trips**.
///
/// Compiled for this module's tests only, and not API (`wi-17ec03`): a
/// lost-update store has no caller outside the crate that should be able to
/// build one.
///
/// # It compiles, and that is the finding
///
/// Nothing in [`EventStore::append`]'s signature forbids two round trips, so this
/// type-checks exactly as readily as [`NeonEventStore`] does. A table of adapter
/// shapes that recorded only compiler errors would therefore show this crate as
/// fully compatible with the port — and it is the least capable adapter in the
/// workspace.
///
/// # Why it is wrong here
///
/// Postgres over a real connection can wrap the probe and the write in one
/// transaction, whose locks keep the probe's answer true until the write
/// commits. Neon's
/// `/sql` endpoint has **no interactive transaction**: each round trip is its own
/// implicit transaction, and there is no handle to enrol the second one in the
/// first. So the two statements below are two independent transactions with
/// nothing between them, and the window between them is a full network round
/// trip — tens of milliseconds, not microseconds. A concurrent append that
/// commits inside that window is invisible to the probe and unopposed by the
/// insert, and the store silently accepts a write its append condition forbade.
///
/// That is a **lost update**, not a slow path: the failure is silent, produces no
/// error, and is indistinguishable after the fact from a legitimate append.
///
/// # The distinction this type is easy to misread as
///
/// [`NeonEventStore`]'s own `append` *also* reads the condition and then writes.
/// The difference is that both happen in **one call**, in one transaction that
/// holds the condition's locks throughout. This type's two travel in two
/// requests, and nothing joins them.
#[cfg(test)]
#[derive(Debug, Clone)]
struct ProbeThenWriteStore<T> {
    inner: NeonEventStore<T>,
}

#[cfg(test)]
impl<T> ProbeThenWriteStore<T> {
    /// Wraps a store, replacing its append with the two-round-trip one.
    const fn new(inner: NeonEventStore<T>) -> Self {
        Self { inner }
    }
}

#[cfg(test)]
impl<T: SqlTransport> EventStore for ProbeThenWriteStore<T> {
    type Error = NeonError<T::Error>;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> {
        self.inner.read(query, options)
    }

    /// Appends in two round trips, which is the defect this type exists to name.
    ///
    /// # Errors
    ///
    /// The same set [`NeonEventStore::append`] reports. What is missing is the
    /// refusal a race should have produced: two independent transactions never
    /// elect a loser.
    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        if events.is_empty() {
            return Err(AppendError::NoEvents);
        }
        NeonEventStore::<T>::check_ceilings(events)?;

        // Round trip one: the probe. Its own implicit transaction, which has
        // committed and released its snapshot by the time this `await` resolves.
        if let Some(condition) = condition {
            let probe = self.inner.probe_request(condition);
            let response = self
                .inner
                .transport
                .round_trip(probe)
                .await
                .map_err(|err| AppendError::Store(NeonError::Transport(err)))?;

            let conflict =
                decode_probe_response::<T::Error>(&response, self.inner.config.max_response_bytes)
                    .map_err(AppendError::Store)?;
            if let Some(position) = conflict {
                return Err(AppendError::ConditionViolated(ConditionViolated::at(
                    position,
                )));
            }
        }

        // Round trip two: the write. Nothing in the type system, and nothing in
        // the protocol, connects it to round trip one.
        let insert = SqlRequest::single(self.inner.append_statement(events, None));
        let response = self
            .inner
            .transport
            .round_trip(insert)
            .await
            .map_err(|err| AppendError::Store(NeonError::Transport(err)))?;

        match decode_append_response::<T::Error>(&response, self.inner.config.max_response_bytes) {
            Ok(AppendOutcome::Appended(position)) => Ok(position),
            Ok(AppendOutcome::Conflict(position)) => Err(AppendError::ConditionViolated(
                ConditionViolated::at(position),
            )),
            Err(err) => Err(AppendError::Store(err)),
        }
    }

    // Forwarded, like `read`: this type's declared defect is the two-round-trip
    // append and nothing else, and both of these are single-statement questions
    // that the two-round-trip shape has no way to get wrong.
    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        self.inner.head().await
    }

    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        self.inner.contains_event_id(id).await
    }
}

/// The conflicting position the probe found, if any.
#[cfg(test)]
fn decode_probe_response<E>(
    response: &HttpResponse,
    max_response_bytes: usize,
) -> Result<Option<SequencePosition>, NeonError<E>> {
    let body = decode_body::<E>(response, max_response_bytes)?;
    first_result_set::<E>(&body)?
        .text(0, "conflict")
        .map(position_from_text)
        .transpose()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{
        AppendOutcome, NeonEventStore, ProbeThenWriteStore, decode_append_response,
        decode_read_response,
    };
    use crate::config::NeonConfig;
    use crate::error::NeonError;
    use crate::transport::{HttpResponse, NullTransport, SqlRequest, SqlTransport};
    use happenstance_core::{
        AppendCondition, AppendError, Event, EventStore, Query, QueryItem, ReadOptions,
        SequencePosition, SequencedEvent, Tags,
    };
    // What only the tests of the ingest builder name, below, which are
    // compiled with the builder: behind `sync`.
    #[cfg(feature = "sync")]
    use {
        super::ingest::refusal_statement,
        crate::migration::MIGRATION_1,
        happenstance_core::{EventId, RecordedAt, StoreId},
        happenstance_sync::{IngestGroup, ReplicatedEvent},
    };

    fn store() -> NeonEventStore<NullTransport> {
        NeonEventStore::new(
            NullTransport::new(),
            NeonConfig::default().with_schema("hs_1"),
        )
    }

    /// Both stores satisfy the **bare** flavour at a concrete transport.
    fn assert_bare_flavour<S: EventStore>() {}

    #[test]
    fn both_stores_are_bare_event_stores() {
        assert_bare_flavour::<NeonEventStore<NullTransport>>();
        assert_bare_flavour::<ProbeThenWriteStore<NullTransport>>();
    }

    #[test]
    fn a_store_can_be_built_without_a_transport() {
        let _wrapped = ProbeThenWriteStore::new(store());
    }

    /// Every statement this adapter emits names its schema.
    ///
    /// The fixture's isolation is one schema per instance and nothing else — the
    /// proxy discards `options=-c search_path=…` — so an unqualified name is an
    /// instance reading another instance's rows. It is worth a test rather than a
    /// review, because the failure is invisible until two fixtures run at once.
    ///
    /// Two statements name no relation at all, and are exempt by their exact
    /// text: the ingest's `SAVEPOINT`, and its refusal, a `DO` block that reads
    /// two transaction-local settings. The refusal's exemption is checked rather
    /// than assumed: that statement must not grow a query against any table.
    #[test]
    #[cfg(feature = "sync")]
    fn no_statement_leaves_a_name_unqualified() {
        // The refusal's exemption is an allowlist, not a blocklist: outside its
        // quoted literals it may hold these words and nothing else, so no word
        // that reaches a relation (`FROM`, `PERFORM`, `nextval`, ...) can be
        // added to it unseen.
        const REFUSAL_WORDS: [&str; 14] = [
            "DO",
            "$sy38$",
            "BEGIN",
            "IF",
            "current_setting",
            "true",
            "THEN",
            "RAISE",
            "EXCEPTION",
            "USING",
            "ERRCODE",
            "MESSAGE",
            "DETAIL",
            "END",
        ];
        let store = store();
        let tags = Tags::from_pairs([("k", "v")]).unwrap();
        let condition =
            AppendCondition::new(Query::from_item(QueryItem::tagged(tags.clone()).unwrap()))
                .after_every_guard_opt(SequencePosition::new(3));
        let event = Event::new("T", b"x".to_vec()).unwrap().with_tags(tags);
        let foreign = foreign_rows(1);
        let refusal = refusal_statement().query;
        let unquoted: String = refusal.split('\'').step_by(2).collect::<Vec<_>>().join(" ");
        for word in unquoted
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
            .filter(|word| !word.is_empty())
        {
            assert!(
                REFUSAL_WORDS.contains(&word),
                "the refusal is exempt only while it names no relation, and `{word}` is not \
                 one of its words: {refusal}"
            );
        }

        let requests = [
            store.read_request(&Query::all(), ReadOptions::new(), None),
            store.probe_request(&condition),
            SqlRequest::single(store.append_statement(core::slice::from_ref(&event), None)),
            store
                .ingest_request::<std::io::Error>(&[IngestGroup::new(
                    &foreign,
                    core::slice::from_ref(&event),
                )])
                .unwrap(),
            SqlRequest::single(store.append_statement(&[event], Some(&condition))),
        ];
        for request in &requests {
            for statement in request.statements.iter().filter(|statement| {
                statement.query != refusal && statement.query != "SAVEPOINT written"
            }) {
                assert!(
                    statement.query.contains(r#""hs_1"."#),
                    "an unqualified name reaches the server: {}",
                    statement.query
                );
            }
        }
    }

    /// An append is one statement in one round trip, conditional or not. Where
    /// the function refuses the session's isolation level, it is sent once more
    /// as a batch that names the level it is right at.
    ///
    /// `SqlRequest::headers` returns an empty vec below two statements, and the
    /// endpoint ignores `Neon-Batch-Isolation-Level` on the single form — both
    /// measured — so the second send must carry two. Rejects one that resends the
    /// single statement, which a database whose default is higher refuses for
    /// ever, and one at the store's configured level.
    #[tokio::test]
    async fn an_append_refused_its_isolation_level_is_sent_again_with_the_header() {
        const REFUSED: &[u8] = br#"{"message":"an append needs READ COMMITTED","code":"HS003","detail":null,"hint":null,"severity":"ERROR"}"#;

        let transport = Scripted::answering(200, APPENDED);
        conditional(&transport).await.unwrap();
        let sent = transport.sent.take();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].statements.len(), 1);
        assert!(sent[0].headers().is_empty());

        let transport = Scripted::answering(400, REFUSED);
        let outcome = conditional(&transport).await;
        assert!(matches!(outcome, Err(AppendError::Store(_))), "{outcome:?}");
        let sent = transport.sent.take();
        assert_eq!(sent.len(), 2);
        assert_eq!(
            sent[1].statements.last().map(|last| &last.query),
            sent[0].statements.first().map(|first| &first.query)
        );
        assert!(
            sent[1]
                .headers()
                .contains(&("Neon-Batch-Isolation-Level", "ReadCommitted")),
            "{:?}",
            sent[1].headers()
        );
    }

    /// `None` is position zero, never a literal `NULL`.
    ///
    /// `position > NULL` is `NULL` for every row, so the guard would match
    /// nothing and the condition would admit every append — a rejection that
    /// looks like an acceptance, and the one arithmetic slip in this file that no
    /// type could catch.
    #[test]
    fn an_unbounded_guard_compares_against_zero() {
        let store = store();
        let condition = AppendCondition::new(Query::all());
        let guard = store.guard(&condition).sql.unwrap();
        assert!(guard.contains("position > 0"));
        assert!(!guard.contains("NULL"));
    }

    /// The guard is an argument of the append, and reads its values from an
    /// argument beside it rather than from the append's own parameters.
    ///
    /// Rejects a guard numbered as part of the statement around it, which would
    /// bind the locked names as an event type.
    #[test]
    fn the_appends_guard_reads_its_own_values() {
        let store = store();
        let condition = AppendCondition::new(Query::from_item(QueryItem::of_types(["A"]).unwrap()));
        let event = Event::new("T", b"x".to_vec()).unwrap();

        let append = store.append_statement(core::slice::from_ref(&event), Some(&condition));
        assert!(!append.query.contains("event_type"), "{}", append.query);
        let [locked, guard, values, batch] = append.params.as_slice() else {
            panic!("four arguments: {:?}", append.params);
        };
        assert_eq!(*locked, serde_json::json!(["type:A"]));
        assert!(guard.as_str().unwrap().contains("event_type IN ($1[1])"));
        assert_eq!(*values, serde_json::json!(["A"]));
        assert_eq!(*batch, super::encode_batch(core::slice::from_ref(&event)));

        // With no condition there is nothing to lock exclusively or to read.
        let append = store.append_statement(&[event], None);
        assert_eq!(
            append.params[..3],
            [
                serde_json::json!([]),
                serde_json::Value::Null,
                serde_json::json!([])
            ]
        );
    }

    #[test]
    fn a_zero_limit_reads_nothing_rather_than_everything() {
        let store = store();
        let options = ReadOptions::new().limit(0);
        assert!(
            store.read_request(&Query::all(), options, None).statements[0]
                .query
                .ends_with("LIMIT 0")
        );
    }

    /// The `ORDER BY` names the table's column and not the output alias.
    ///
    /// A bare `ORDER BY position` binds to `position::text AS position` in the
    /// SELECT list, because Postgres resolves output-column names first there —
    /// and then the log comes back in lexicographic order: 1, 10, 100, 101, …,
    /// 11, 110. It is correct for every batch under ten events, which is why the
    /// whole event-store family passed it and only the 128-event minimum-batch
    /// rule and the model family did not.
    #[test]
    fn the_order_by_names_the_column_and_not_the_text_alias() {
        let store = store();
        let sql = store
            .read_request(&Query::all(), ReadOptions::new(), None)
            .statements[0]
            .query
            .clone();
        assert!(
            sql.contains(r#"ORDER BY "hs_1"."event".position ASC"#),
            "the sort must be over the bigint column, not the `::text` projection: {sql}"
        );
    }

    /// Reading backwards swaps the comparisons, not the roles.
    #[test]
    fn backwards_bounds_the_older_end_with_to() {
        let store = store();
        let options = ReadOptions::new()
            .from(SequencePosition::new(9).unwrap())
            .to(SequencePosition::new(2).unwrap())
            .backwards();
        let sql = store.read_request(&Query::all(), options, None).statements[0]
            .query
            .clone();
        assert!(sql.contains("position <= 9"), "{sql}");
        assert!(sql.contains("position >= 2"), "{sql}");
        assert!(sql.contains("position DESC"), "{sql}");
    }

    /// A peer's store: an identity this store did not mint.
    #[cfg(feature = "sync")]
    const PEER: StoreId = StoreId::from_bytes([7; 16]);

    /// `count` rows from [`PEER`], at the peer's positions `1..=count`.
    ///
    /// Those positions are the *peer's*, carried as data. None is a position this
    /// store assigned, so the rule against asserting literal positions does not
    /// reach them: they are compared against what went in, not against a log.
    #[cfg(feature = "sync")]
    fn foreign_rows(count: usize) -> Vec<ReplicatedEvent> {
        (1..=count)
            .map(|n| {
                let number = n.to_string();
                ReplicatedEvent::new(
                    EventId::new(
                        PEER,
                        SequencePosition::new(u64::try_from(n).unwrap()).unwrap(),
                    ),
                    // Negative on purpose. `RecordedAt` is `i64` and admits times
                    // before the epoch; VT-9's falsifier is an ingest that cannot
                    // carry one.
                    RecordedAt::from_millis(-i64::try_from(n).unwrap()),
                    Event::new("Replicated", number.clone().into_bytes())
                        .unwrap()
                        .with_tags(Tags::from_pairs([("n", number.as_str())]).unwrap()),
                )
            })
            .collect()
    }

    /// Splits `rows` into groups of 1, 3, 2 and 5 rows in rotation, the last
    /// one short, with `compensation` on every other group.
    #[cfg(feature = "sync")]
    fn mixed_groups<'a>(
        rows: &'a [ReplicatedEvent],
        compensation: &'a [Event],
    ) -> Vec<IngestGroup<'a>> {
        let mut groups = Vec::new();
        let mut rest = rows;
        for size in [1, 3, 2, 5].into_iter().cycle() {
            if rest.is_empty() {
                break;
            }
            let (events, tail) = rest.split_at(size.min(rest.len()));
            let compensation = if groups.len() % 2 == 0 {
                compensation
            } else {
                &[]
            };
            groups.push(IngestGroup::new(events, compensation));
            rest = tail;
        }
        groups
    }

    /// Whitespace collapsed to single spaces, so SQL laid out for reading and SQL
    /// laid out for `format!` compare as the same text.
    #[cfg(feature = "sync")]
    fn squeeze(sql: &str) -> String {
        sql.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The partial unique index's column list and predicate, read out of the
    /// migration file rather than out of the builder, so the two can disagree.
    #[cfg(feature = "sync")]
    fn origin_index_from_migration() -> (String, String) {
        let start = MIGRATION_1
            .find("CREATE UNIQUE INDEX IF NOT EXISTS @origin_idx@")
            .unwrap();
        let rest = &MIGRATION_1[start..];
        let statement = &rest[..rest.find(';').unwrap()];
        let columns = &statement[statement.find('(').unwrap()..=statement.find(')').unwrap()];
        let predicate = &statement[statement.find("WHERE").unwrap() + "WHERE".len()..];
        (squeeze(columns), squeeze(predicate))
    }

    /// A `jsonb` parameter, parsed back into its elements.
    #[cfg(feature = "sync")]
    fn elements(param: &serde_json::Value) -> Vec<serde_json::Value> {
        serde_json::from_str(param.as_str().unwrap()).unwrap()
    }

    /// An element's keys, sorted: `serde_json`'s `preserve_order` is a feature
    /// any crate in the build can switch on.
    #[cfg(feature = "sync")]
    fn keys(element: &serde_json::Value) -> Vec<&str> {
        let mut keys: Vec<&str> = element
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        keys
    }

    /// An ingest batch is one write statement in one request at every size, and
    /// its text does not grow with the batch — only its two parameters do.
    ///
    /// Structural evidence for SY-14, not a measurement of it. An adapter unit
    /// test counting its own statements, which CF-33's ban on operation counts
    /// in the conformance suite does not reach. 1000 is past the append ceiling
    /// on purpose; the builder applies none.
    ///
    /// The request carries a second statement since #108's part C, the
    /// constant refusal SY-38 needs, and so it is the batch form at
    /// `REPEATABLE READ` (the owner's decision D5 on that part's plan), and a
    /// third since #420, the write-group stamp, which must follow the write in
    /// the same transaction (`write_group/tests.rs` pins its shape). The write
    /// is still one statement, and everything asserted of it is as it was.
    #[test]
    #[cfg(feature = "sync")]
    fn ingest_batch_is_one_statement_regardless_of_size() {
        use base64::Engine as _;

        let store = store();
        let (columns, predicate) = origin_index_from_migration();
        let target = format!("ON CONFLICT {columns} WHERE {predicate} DO NOTHING");
        let peer = super::BASE64.encode(PEER.to_bytes());
        let compensation = [Event::new("Compensated", b"c".to_vec()).unwrap()];
        let refusal = refusal_statement();

        let mut texts = Vec::new();
        for size in [1, 2, 64, 1000] {
            let rows = foreign_rows(size);
            let groups = mixed_groups(&rows, &compensation);
            assert!(size < 2 || groups.len() > 1, "{size} rows must span groups");
            let request = store.ingest_request::<std::io::Error>(&groups).unwrap();
            // The request opens with the locks, the draw and the savepoint
            // (SY-40, #587); everything below is asserted of what follows.
            let statements = super::ingest::after_opening(&request, &store.config);

            assert_eq!(
                request.statements.len(),
                6,
                "{size} rows: the opening three, the write, the refusal, the write-group stamp"
            );
            assert_eq!(
                request.statements[1].params[2],
                groups
                    .iter()
                    .map(|group| group.events.len() + group.compensation.len())
                    .sum::<usize>()
                    .to_string(),
                "a position for everything the call could write"
            );
            assert_eq!(
                statements.len(),
                3,
                "{size} rows: the write, then the refusal, then the write-group stamp"
            );
            assert_eq!(
                statements[1].query, refusal.query,
                "the refusal is a constant, at every size"
            );
            assert!(statements[1].params.is_empty());
            assert!(
                request
                    .headers()
                    .contains(&("Neon-Batch-Isolation-Level", "RepeatableRead")),
                "the batch form at REPEATABLE READ: {:?}",
                request.headers()
            );
            let statement = &statements[0];
            assert!(
                squeeze(&statement.query).contains(&target),
                "the conflict target must restate the migration's partial index \
                 ({target}), or Postgres will not infer it: {}",
                statement.query
            );
            assert_eq!(
                statement.query.matches("INSERT INTO").count(),
                2,
                "the foreign rows' insert and the compensation's, and no other"
            );

            assert_eq!(
                statement.params.len(),
                2,
                "the foreign rows, then the compensation"
            );
            let foreign = elements(&statement.params[0]);
            let local = elements(&statement.params[1]);
            assert_eq!(foreign.len(), size);

            let row_groups = groups
                .iter()
                .enumerate()
                .flat_map(|(index, group)| core::iter::repeat_n(index, group.events.len()));
            for ((element, row), group) in foreign.iter().zip(&rows).zip(row_groups) {
                assert_eq!(keys(element), ["d", "g", "k", "m", "p", "r", "s", "t"]);
                assert_eq!(element["k"], group);
                assert_eq!(element["s"], peer.as_str());
                assert_eq!(
                    element["p"],
                    i64::try_from(row.id.position().get()).unwrap()
                );
                assert_eq!(element["r"], row.recorded_at.as_millis());
            }

            let compensated: Vec<usize> = groups
                .iter()
                .enumerate()
                .flat_map(|(index, group)| core::iter::repeat_n(index, group.compensation.len()))
                .collect();
            assert_eq!(local.len(), compensated.len());
            for (element, group) in local.iter().zip(compensated) {
                assert_eq!(
                    keys(element),
                    ["d", "g", "k", "m", "t"],
                    "compensation is local: its origin is minted, never sent"
                );
                assert_eq!(element["k"], group);
            }

            texts.push(statement.query.clone());
        }
        assert!(
            texts.windows(2).all(|pair| pair[0] == pair[1]),
            "the statement's text must not depend on the batch's size"
        );
    }

    /// Foreign rows keep the origin they arrived with; compensation is stamped
    /// exactly as an append stamps its rows, and only for a group that landed.
    #[test]
    #[cfg(feature = "sync")]
    fn ingest_carries_foreign_origin_and_stamps_compensation_like_append() {
        let store = store();
        let event = Event::new("T", b"x".to_vec()).unwrap();
        let rows = foreign_rows(1);
        // The append's insert is in the function the migration installs.
        let append = crate::migration::event_log_request(&store.config)
            .statements
            .into_iter()
            .find_map(|statement| {
                let at = statement.query.find("INSERT INTO \"hs_1\".\"event\" ")?;
                Some(statement.query[at..].to_owned())
            })
            .unwrap();
        let request = store
            .ingest_request::<std::io::Error>(&[IngestGroup::new(
                &rows,
                core::slice::from_ref(&event),
            )])
            .unwrap();
        let ingest = super::ingest::after_opening(&request, &store.config)[0]
            .query
            .clone();

        let own_store = format!(
            "(SELECT v FROM {} WHERE k = 'store_id')",
            store.config.qualified_meta()
        );
        let own_time = "(extract(epoch FROM statement_timestamp()) * 1000)::bigint";
        for stamp in [own_store.as_str(), own_time] {
            assert!(append.contains(stamp), "append stamps with {stamp}");
            assert_eq!(
                ingest.matches(stamp).count(),
                1,
                "the compensation insert stamps with {stamp}, and the foreign one does not"
            );
        }
        // The insert head — table, columns, the event columns' projection — is
        // append's, taken from append's own text, and both ingest inserts carry
        // it. A hand-copied ingest insert drifts from this the first time either
        // side is edited alone.
        let head_end = append.find("b.tags, ").unwrap() + "b.tags, ".len();
        let head = &append[..head_end];
        assert_eq!(
            ingest.matches(head).count(),
            2,
            "both ingest inserts are append's insert: {head}"
        );
        // The foreign rows carry the peer's origin and, since #420, the
        // provisional write group the request's stamp replaces.
        assert!(ingest.contains(&format!(
            "{head}b.origin_store, b.origin_position, b.recorded_at, {} FROM",
            super::write_group::PROVISIONAL_GROUP
        )));
        assert!(
            ingest.contains("IN (SELECT grp FROM won)"),
            "compensation is gated on its group having landed a row (SY-11)"
        );
        assert!(
            !ingest.contains("NOT EXISTS"),
            "an ingest evaluates no condition (SY-1), and dedupes in the write (VT-8)"
        );

        // SY-38 is decided by the write: the claims are read from the insert's
        // own `RETURNING`, and the event table is named only as the target of
        // the two inserts and by `diverged`, so nothing looks the claims up
        // ahead of the write (ADR-0098 item 2).
        assert!(
            ingest.contains("claimed AS (SELECT f.ord FROM ins "),
            "the claims are the rows that landed: {ingest}"
        );
        let event_table = store.config.qualified_event();
        // SY-42's comparison is the one read of the log. It is the last CTE,
        // and only the final `SELECT` names it, to report it: a write or a
        // gate that read it would be the lookup VT-8 and SY-38 rule out.
        let (writes, comparison) = ingest
            .split_once(", diverged AS (")
            .expect("the comparison is a CTE of its own");
        assert_eq!(
            writes.matches(&event_table).count(),
            writes
                .matches(&format!("INSERT INTO {event_table}"))
                .count(),
            "the event table is read by nothing but the comparison: {ingest}"
        );
        assert_eq!(comparison.matches(&event_table).count(), 1);
        assert!(!writes.contains("diverged"), "{ingest}");
        assert_eq!(comparison.matches("FROM diverged").count(), 1);
        // And a call that is about to be refused writes no compensation, or a
        // compensation drawn onto a landed claim's position would raise a
        // unique violation in place of the refusal.
        assert!(
            ingest.contains(
                "WHERE u.grp IN (SELECT grp FROM won) AND (SELECT count(*) FROM claimed) = 0"
            ),
            "compensation is gated on nothing having been claimed (SY-38): {ingest}"
        );
    }

    /// An origin position the `bigint` column cannot hold is refused, not
    /// saturated.
    ///
    /// Rejects the saturating conversion a query bound gets away with: two
    /// events at `u64::MAX` and `u64::MAX - 1` would both be sent as
    /// `i64::MAX`, the second would meet the first under the unique index, and
    /// the ingest would count it as a re-delivery with no error anywhere.
    #[test]
    #[cfg(feature = "sync")]
    fn an_origin_position_past_bigint_is_refused_not_saturated() {
        let store = store();
        let rows: Vec<ReplicatedEvent> = [u64::MAX, u64::MAX - 1]
            .into_iter()
            .map(|position| {
                ReplicatedEvent::new(
                    EventId::new(PEER, SequencePosition::new(position).unwrap()),
                    RecordedAt::from_millis(0),
                    Event::new("Replicated", b"x".to_vec()).unwrap(),
                )
            })
            .collect();

        let refused = store.ingest_request::<std::io::Error>(&[IngestGroup::new(&rows, &[])]);
        match refused {
            Err(NeonError::OriginPositionOutOfRange { position }) => {
                assert_eq!(position, u64::MAX);
            }
            Err(other) => panic!("expected OriginPositionOutOfRange, got {other:?}"),
            Ok(request) => panic!(
                "an unrepresentable origin was encoded: {:?}",
                request.statements[0].params[0]
            ),
        }
    }

    /// A conditional append that won, in the single form's shape.
    const APPENDED: &[u8] = br#"{"fields":[],"rows":[{"identified":"true","violated":null,"last":"5"}],"command":"SELECT","rowCount":1,"rowAsArray":false}"#;

    /// A conditional append that lost.
    const CONFLICTED: &[u8] = br#"{"fields":[],"rows":[{"identified":"true","violated":"3","last":null}],"command":"SELECT","rowCount":1,"rowAsArray":false}"#;

    /// A body recorded from the live endpoint: a serialisation failure.
    const SERIALISATION_FAILURE: &[u8] = br#"{"message":"could not serialize access due to read/write dependencies among transactions","code":"40001","detail":null,"hint":"The transaction might succeed if retried.","severity":"ERROR"}"#;

    fn decode(
        body: &'static [u8],
        status: u16,
    ) -> Result<AppendOutcome, NeonError<std::io::Error>> {
        decode_append_response(&HttpResponse::new(status, body), 64 * 1024)
    }

    /// Read the same from either form: the batch an append falls back to answers
    /// with its `SELECT 1` first.
    #[test]
    fn the_last_position_is_the_one_the_append_answered() {
        const BATCHED: &[u8] = br#"{"results":[{"fields":[],"rows":[{"?column?":1}],"command":"SELECT","rowCount":1,"rowAsArray":false},{"fields":[],"rows":[{"identified":"true","violated":null,"last":"5"}],"command":"SELECT","rowCount":1,"rowAsArray":false}]}"#;
        for body in [APPENDED, BATCHED] {
            match decode(body, 200) {
                Ok(AppendOutcome::Appended(position)) => assert_eq!(position.get(), 5),
                other => panic!("expected an append, got {:?}", other.err()),
            }
        }
    }

    #[test]
    fn a_conflict_carries_the_position_the_guard_found() {
        match decode(CONFLICTED, 200) {
            Ok(AppendOutcome::Conflict(position)) => assert_eq!(position.get(), 3),
            other => panic!("expected a conflict, got {:?}", other.err()),
        }
    }

    /// A conditional append against a schema with no identity row whose
    /// condition also fails. The missing identity outranks the conflict, as it
    /// does on Postgres, which reads the identity before it checks the
    /// condition: a caller told `Conflict` would re-decide and retry an append
    /// that can never succeed. Seen on the live endpoint (#104).
    #[test]
    fn a_missing_identity_outranks_a_conflict() {
        const UNIDENTIFIED_AND_CONFLICTED: &[u8] = br#"{"fields":[],"rows":[{"identified":"false","violated":"1","last":null}],"command":"SELECT","rowCount":1,"rowAsArray":false}"#;
        match decode(UNIDENTIFIED_AND_CONFLICTED, 200) {
            Err(NeonError::MissingIdentity) => {}
            other => panic!("expected MissingIdentity, got {other:?}"),
        }
    }

    /// A server's refusal, decoded from the endpoint's own rendering.
    #[test]
    fn a_serialisation_failure_arrives_as_a_sql_error_with_its_sqlstate() {
        let error = decode(SERIALISATION_FAILURE, 400).expect_err("a 400 is not an outcome");
        match error {
            NeonError::Sql(sql) => assert!(
                sql.is_serialization_failure(),
                "an append matches on the SQLSTATE and nothing else"
            ),
            other => panic!("expected a SQL error, got {other:?}"),
        }
    }

    /// A transport that answers every round trip with one recorded body, and
    /// keeps what it was sent. Never a network: what a real endpoint answers is
    /// checked by CI's `live-neon` job.
    struct Scripted {
        status: u16,
        body: &'static [u8],
        sent: core::cell::RefCell<Vec<SqlRequest>>,
    }

    impl Scripted {
        fn answering(status: u16, body: &'static [u8]) -> Self {
            Self {
                status,
                body,
                sent: core::cell::RefCell::default(),
            }
        }
    }

    impl SqlTransport for &Scripted {
        type Error = std::io::Error;

        fn round_trip(
            &self,
            request: SqlRequest,
        ) -> impl Future<Output = Result<HttpResponse, Self::Error>> {
            self.sent.borrow_mut().push(request);
            core::future::ready(Ok(HttpResponse::new(self.status, self.body)))
        }

        fn reads_settled(&self) -> impl Future<Output = ()> {
            core::future::ready(())
        }
    }

    async fn conditional(
        transport: &Scripted,
    ) -> Result<SequencePosition, AppendError<NeonError<std::io::Error>>> {
        let store = NeonEventStore::new(transport, NeonConfig::default().with_schema("hs_1"));
        let event = Event::new("T", b"x".to_vec()).unwrap();
        let condition = AppendCondition::new(Query::all());
        store.append(&[event], Some(&condition)).await
    }

    /// An abort another writer caused is `Busy`, carrying the endpoint's own
    /// error, after one attempt.
    ///
    /// Rejects reporting it as `Store`, as this store did until `0.4.0`, and
    /// sending the append again, as it did until `0.9.0`: an append that waited
    /// for as long as `lock_timeout` allows would then wait that long eight
    /// times over.
    #[tokio::test]
    async fn an_abort_another_writer_caused_is_busy_on_the_first_attempt() {
        const LOCK_TIMEOUT: &[u8] = br#"{"message":"canceling statement due to lock timeout","code":"55P03","detail":null,"hint":null,"severity":"ERROR"}"#;
        for (body, code) in [(LOCK_TIMEOUT, "55P03"), (SERIALISATION_FAILURE, "40001")] {
            let transport = Scripted::answering(400, body);
            let outcome = conditional(&transport).await;
            assert_eq!(transport.sent.borrow().len(), 1);
            match outcome {
                Err(AppendError::Busy(NeonError::Sql(sql))) => {
                    assert_eq!(sql.code.as_deref(), Some(code));
                }
                other => panic!("{code} must be `Busy`, got {other:?}"),
            }
        }
    }

    /// Any other SQL error is an answer too, and still `Store`: `Busy` is the
    /// one the endpoint's abort vouches for, not every error it renders.
    #[tokio::test]
    async fn another_sql_error_is_store_on_the_first_attempt() {
        const UNIQUE: &[u8] = br#"{"message":"duplicate key value violates unique constraint","code":"23505","detail":null,"hint":null,"severity":"ERROR"}"#;
        let transport = Scripted::answering(400, UNIQUE);
        let outcome = conditional(&transport).await;
        assert_eq!(transport.sent.borrow().len(), 1);
        assert!(
            matches!(outcome, Err(AppendError::Store(NeonError::Sql(ref sql))) if sql.is_unique_violation()),
            "got {outcome:?}"
        );
    }

    /// A body over the ceiling is refused before it is parsed.
    #[test]
    fn an_oversized_body_is_refused_without_being_read() {
        let error = decode_append_response::<std::io::Error>(&HttpResponse::new(200, APPENDED), 4)
            .expect_err("a body over the ceiling is not an outcome");
        assert!(matches!(error, NeonError::ResponseTooLarge { .. }));
    }

    /// A row recorded from the live endpoint, through the adapter's own `SELECT`.
    const READ_ROW: &[u8] = br#"{"fields":[],"command":"SELECT","rowCount":1,"rows":[{"position":"2","event_type":"Enrolled","data":"3q2+7w==","metadata":null,"tags":["course:c1","student:s1"],"origin_store":"HYfjIWOxSmyhl/na/L7bag==","origin_position":"2","recorded_at":"1757203200000"}]}"#;

    #[test]
    fn a_recorded_row_decodes_into_the_event_that_was_written() {
        let (events, next) =
            decode_read_response::<std::io::Error>(&HttpResponse::new(200, READ_ROW), 64 * 1024)
                .expect("a recorded row decodes");
        assert!(
            next.is_none(),
            "an answer that names no ceiling is the last"
        );
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!(event.position.get(), 2);
        assert_eq!(event.event.event_type().as_str(), "Enrolled");
        assert_eq!(event.event.data().to_vec(), vec![0xde, 0xad, 0xbe, 0xef]);
        assert!(
            event.event.metadata().is_none(),
            "`None` and `Some(empty)` are different values and a rule says so"
        );
        assert_eq!(event.event.tags().len(), 2);
        assert_eq!(event.id.position().get(), 2);
    }

    /// A compiling call site for the contract crate's own generic helper.
    ///
    /// Worth having because [`NeonReadStream`](super::NeonReadStream) borrows
    /// `&self` — it holds the transport reference it will send through — and a
    /// generic helper that took the stream by value with a `'static` bound would
    /// reject it. `read_decision_model` does not, so the borrowing stream is
    /// inside what the port actually promises.
    async fn accepts_the_generic_helper<T: SqlTransport>(
        store: &NeonEventStore<T>,
        query: &Query,
    ) -> Result<(Vec<SequencedEvent>, Option<SequencePosition>), NeonError<T::Error>> {
        happenstance_core::read_decision_model(store, query).await
    }

    #[test]
    fn the_generic_helper_call_site_compiles() {
        let _ = accepts_the_generic_helper::<NullTransport>;
    }

    // `remint_identity`, and the append's refusal without an identity row
    // (#104). A child file, so this module's lines stay where they are cited.
    mod remint;

    /// The ceilings clear the floors every store must clear.
    #[test]
    fn the_stated_ceilings_clear_the_specification_floors() {
        const {
            assert!(
                NeonEventStore::<NullTransport>::MAX_EVENT_DATA_LEN
                    >= happenstance_core::MIN_SUPPORTED_EVENT_DATA_LEN
            );
            assert!(
                NeonEventStore::<NullTransport>::MAX_TAGS_PER_EVENT
                    >= happenstance_core::MIN_SUPPORTED_TAGS_PER_EVENT
            );
            assert!(
                NeonEventStore::<NullTransport>::MAX_EVENTS_PER_BATCH
                    >= happenstance_core::MIN_SUPPORTED_EVENTS_PER_BATCH
            );
        }
    }
}

// `happenstance-sync`'s ingest port over this module's insert builder (#108,
// part C). A child so it reaches the builder, the transport and the decoders
// without widening any of them, and behind `sync` because that is the only
// build in which `happenstance-sync` is a dependency. Declared last, so the
// lines above keep the numbers the specification and the decisions cite.
#[cfg(feature = "sync")]
mod ingest;

// `remint_identity` and the shared identity decoder (#104). A child for the
// same two reasons, and in every build: a re-mint is not replication.
mod remint;

// The write-group port (#420, SY-39): the log read back in the writes that
// made it, and the stamp an ingest's request ends with. A child for the
// reasons `ingest` is one, and behind `sync` with it; the column it reads is
// written unconditionally, by `insert_sql::insert`.
#[cfg(feature = "sync")]
mod write_group;

// The append as one call of migration 5's function (#587), in every build.
mod writer;

// `NeonSyncPeer` (#131): the group read, the ingest, the watermark and the
// identity read fused into one request per pull and one per push. A child for
// the reasons `ingest` and `write_group` are, behind `sync` with them, and
// declared last for the line numbers above.
#[cfg(feature = "sync")]
mod sync_peer;

// The schema version every statement requires (#579), in every build.
mod schema;

#[cfg(feature = "sync")]
#[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
pub use sync_peer::{NeonPeerError, NeonSyncPeer};
