//! The event store.
//!
//! # Atomicity
//!
//! A Durable Object holds other requests back while its storage works. A
//! browser does not, so this store provides that itself: an append takes the
//! write lock, checks its condition, writes its events and commits inside one
//! call to `poll`. Nothing else on the page can run in between, and an append
//! that fails halfway rolls back.
//!
//! # Cancellation
//!
//! ES-23 asks every adapter what dropping an `append` future does. Here,
//! nothing: there is no `.await` in the body, so a future polled once has
//! finished before `poll` returns, and one never polled has written nothing.
//! An append that has begun cannot be cancelled. A caller MUST NOT read a
//! dropped future as evidence either way, because code written against the port
//! may be given another store next. To settle a doubtful append, send the
//! identical batch again with its condition (ES-24).
//!
//! `tests/cancellation_statement.rs` fails if an `.await` appears in the body.
//!
//! # Blocking
//!
//! Every call runs SQLite on the thread that polls it. That is a dedicated
//! worker wherever the log is kept for good, because the browser gives out the
//! file handles nowhere else, so the page itself does not wait.

use std::cell::RefCell;
use std::rc::Rc;

use futures_core::Stream;
use happenstance_core::{
    AppendCondition, AppendError, ConditionViolated, Event, EventId, EventStore, Guard, Query,
    ReadOptions, SequencePosition, SequencedEvent, StoreId, StoreLimit,
};
use rusqlite::{Connection, OptionalExtension as _, Statement, TransactionBehavior};

use crate::error::BrowserEventStoreError;
use crate::query_sql::{self, TagCounts, Window};
use crate::turn::Turn;
use crate::{row, schema};

#[cfg(feature = "sync")]
mod ingest;
mod read;
#[cfg(feature = "sync")]
mod write_group;

/// One event store over one SQLite connection.
///
/// **A clone is another handle onto the same log.** Clones share the connection
/// through an [`Rc`], so none of them can leave the thread, and this crate
/// implements the bare [`EventStore`] and never the `Send` flavour.
///
/// The [`RefCell`] is what lets `append` borrow the connection mutably through
/// `&self`. No borrow is held between two calls to `poll`, so two handles in
/// use at once never meet inside it.
#[derive(Debug, Clone)]
pub struct BrowserEventStore {
    connection: Rc<RefCell<Connection>>,
}

impl BrowserEventStore {
    /// The largest payload one event may carry, in bytes.
    pub const MAX_EVENT_DATA_LEN: usize = 1_048_576;

    /// The most tags one event may carry.
    pub const MAX_TAGS_PER_EVENT: usize = 128;

    /// The most events one append may carry.
    pub const MAX_EVENTS_PER_BATCH: usize = 256;

    /// Opens a store over a connection, creating its tables if the file is new.
    ///
    /// For a log that survives a reload, open it through
    /// `OriginStorage` instead, which exists on `wasm32` only. A connection you
    /// open yourself there is in memory, and goes with the page.
    ///
    /// Two stores may be open on one file in the same worker, because every store
    /// there takes turns: one that is called while another is at work answers
    /// [`Reentered`](BrowserEventStoreError::Reentered). **A browser has no locks
    /// between connections**, so nothing else would keep them apart. Do not hold
    /// a transaction or a half-read query open on the file through a connection
    /// of your own: the store would write in the middle of it.
    ///
    /// The file keeps SQLite's rollback journal, because the write-ahead log
    /// needs shared memory that no browser storage has.
    ///
    /// # Errors
    ///
    /// SQLite failed, the file is at a version this build does not read, or
    /// another store was at work.
    pub fn new(connection: Connection) -> Result<Self, BrowserEventStoreError> {
        Self::open(|| Ok(connection))
    }

    /// As [`new`](Self::new), making the connection only once it is this store's
    /// turn. To make one creates the file, and a refused call must not.
    pub(crate) fn open(
        connect: impl FnOnce() -> rusqlite::Result<Connection>,
    ) -> Result<Self, BrowserEventStoreError> {
        let _held = Turn::take().ok_or(BrowserEventStoreError::Reentered)?;
        let mut connection = connect()?;
        schema::configure(&connection)?;
        schema::prepare(&mut connection)?;
        Ok(Self {
            connection: Rc::new(RefCell::new(connection)),
        })
    }

    /// Opens an empty store in memory, for tests and for trying the crate out.
    ///
    /// # Errors
    ///
    /// SQLite failed.
    pub fn open_in_memory() -> Result<Self, BrowserEventStoreError> {
        Self::new(Connection::open_in_memory()?)
    }

    /// The identity this log gives the events first written to it.
    ///
    /// It is read from the file each time, as every append reads it, so no
    /// handle goes on using one that [`remint_identity`](Self::remint_identity)
    /// has replaced.
    ///
    /// # Errors
    ///
    /// SQLite failed, or the file holds no identity.
    pub fn store_id(&self) -> Result<StoreId, BrowserEventStoreError> {
        self.with(|connection| schema::store_id(connection))
    }

    /// Gives this log a new identity, and returns it.
    ///
    /// **Call it on a log that was restored or copied, before the first append
    /// to it.** The copy and the original would otherwise give two different
    /// events the same identity, and a peer that syncs with both would drop one
    /// of them without a word. The store cannot tell that this happened, because
    /// a copy of the file is the same file.
    ///
    /// Events already in the log keep the identity they have. Calling it when
    /// there was no need does no harm.
    ///
    /// # Errors
    ///
    /// SQLite failed, or the file holds no identity.
    pub fn remint_identity(&self) -> Result<StoreId, BrowserEventStoreError> {
        self.with(schema::remint)
    }

    /// Runs one piece of SQLite work with the connection.
    fn with<T>(
        &self,
        work: impl FnOnce(&mut Connection) -> Result<T, BrowserEventStoreError>,
    ) -> Result<T, BrowserEventStoreError> {
        let _held = Turn::take().ok_or(BrowserEventStoreError::Reentered)?;
        let mut connection = self
            .connection
            .try_borrow_mut()
            .map_err(|_| BrowserEventStoreError::Reentered)?;
        work(&mut connection)
    }
}

impl EventStore for BrowserEventStore {
    type Error = BrowserEventStoreError;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> {
        read::Pages::new(self.clone(), query.clone(), options)
    }

    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        if events.is_empty() {
            return Err(AppendError::NoEvents);
        }
        check_limits(events.len(), events)?;
        let outcome = self
            .with(|connection| append(connection, events, condition))
            .map_err(AppendError::Store)?;
        match outcome {
            Outcome::Appended(last) => Ok(last),
            Outcome::Refused(at) => Err(AppendError::ConditionViolated(ConditionViolated::at(at))),
        }
    }

    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        self.with(|connection| {
            let highest: Option<i64> =
                connection.query_row("SELECT max(position) FROM event", [], |row| row.get(0))?;
            highest.map(row::position).transpose()
        })
    }

    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        self.with(|connection| {
            let found: Option<i64> = connection
                .query_row(
                    "SELECT 1 FROM event WHERE origin_store = ? AND origin_position = ?",
                    rusqlite::params![&id.store().to_bytes()[..], row::stored(id.position())],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(found.is_some())
        })
    }
}

/// What an append that did not fail did.
enum Outcome {
    /// It wrote every event. The last one is here.
    Appended(SequencePosition),
    /// Its condition no longer held, because of the event here.
    Refused(SequencePosition),
}

/// A limit that was passed. An append and an ingest each report it in the error
/// their own port has for it.
struct OverLimit {
    limit: StoreLimit,
    len: usize,
}

impl From<OverLimit> for AppendError<BrowserEventStoreError> {
    fn from(OverLimit { limit, len }: OverLimit) -> Self {
        Self::ExceedsStoreLimit { limit, len }
    }
}

/// Checks `count` events, which one call would write in one transaction.
fn check_limits<'e>(
    count: usize,
    events: impl IntoIterator<Item = &'e Event>,
) -> Result<(), OverLimit> {
    let within = |limit, len: usize, most: usize| {
        if len > most {
            Err(OverLimit { limit, len })
        } else {
            Ok(())
        }
    };
    within(
        StoreLimit::EventsPerBatch,
        count,
        BrowserEventStore::MAX_EVENTS_PER_BATCH,
    )?;
    for event in events {
        within(
            StoreLimit::EventDataLen,
            event.data().len(),
            BrowserEventStore::MAX_EVENT_DATA_LEN,
        )?;
        within(
            StoreLimit::TagsPerEvent,
            event.tags().len(),
            BrowserEventStore::MAX_TAGS_PER_EVENT,
        )?;
    }
    Ok(())
}

/// Checks the condition and writes the events, in one transaction. Leaving
/// without the commit rolls it back.
fn append(
    connection: &mut Connection,
    events: &[Event],
    condition: Option<&AppendCondition>,
) -> Result<Outcome, BrowserEventStoreError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if condition.is_some() {
        check_lowest(&transaction)?;
    }
    for guard in condition.into_iter().flat_map(AppendCondition::guards) {
        if let Some(conflict) = highest_match(&transaction, guard)? {
            return Ok(Outcome::Refused(conflict));
        }
    }
    let store_id = schema::store_id(&transaction)?;
    let last = write(&transaction, store_id, events)?;
    transaction.commit()?;
    Ok(Outcome::Appended(last))
}

/// Fails if a stored position is below the first there can be.
///
/// Every search starts at 1, so SQLite would pass over such an event without
/// anyone hearing of it, and a condition it breaks would seem to hold.
fn check_lowest(connection: &Connection) -> Result<(), BrowserEventStoreError> {
    let lowest: Option<i64> =
        connection.query_row("SELECT min(position) FROM event", [], |row| row.get(0))?;
    lowest.map(row::position).transpose()?;
    Ok(())
}

/// The highest event that breaks the guard, if one does.
fn highest_match(
    connection: &Connection,
    guard: &Guard,
) -> Result<Option<SequencePosition>, BrowserEventStoreError> {
    let window = Window {
        lo: guard
            .after
            .map_or(1, |after| row::stored(after).saturating_add(1)),
        hi: i64::MAX,
    };
    let counts = TagCounts::read_for(connection, &guard.query)?;
    let mut highest: Option<i64> = None;
    for statement in query_sql::highest(&guard.query, &counts, window) {
        let found: Option<i64> = connection.query_row(
            &statement.sql,
            rusqlite::params_from_iter(statement.params),
            |row| row.get(0),
        )?;
        highest = highest.max(found);
    }
    highest.map(row::position).transpose()
}

/// Writes the events, their tags, their identity and their write group.
fn write(
    connection: &Connection,
    store_id: StoreId,
    events: &[Event],
) -> Result<SequencePosition, BrowserEventStoreError> {
    let recorded_at = now(connection)?;
    let mut rows = Rows::new(connection)?;
    let mut first = None;
    let mut last = 0;
    for event in events {
        if let Some(position) = rows.insert(event, None, recorded_at)? {
            first.get_or_insert(position);
            last = position;
        }
    }
    stamp(connection, store_id, first, None)?;
    row::position(last)
}

/// The time now, in milliseconds since 1970.
///
/// The clock is SQLite's, which asks the browser. `SystemTime::now` panics on
/// this target. It is read once for a call, so a batch carries one time.
fn now(connection: &Connection) -> rusqlite::Result<i64> {
    connection.query_row(
        "SELECT CAST(round(unixepoch('subsec') * 1000) AS INTEGER)",
        [],
        |row| row.get(0),
    )
}

/// An identity another store gave an event, as the two columns hold it.
#[derive(Debug, Clone, Copy)]
struct Origin {
    store: [u8; 16],
    position: i64,
}

/// The statements that put events in the log, for an append and an ingest.
struct Rows<'c> {
    connection: &'c Connection,
    event: Statement<'c>,
    tag: Statement<'c>,
    tag_count: Statement<'c>,
}

impl<'c> Rows<'c> {
    fn new(connection: &'c Connection) -> rusqlite::Result<Self> {
        Ok(Self {
            connection,
            // The one conflict that means the event is already here is named.
            // `INSERT OR IGNORE` would pass over every other one as well.
            event: connection.prepare(
                "INSERT INTO event (event_type, data, metadata, tags, recorded_at, \
                 origin_store, origin_position) VALUES (?, ?, ?, ?, ?, ?, ?) \
                 ON CONFLICT (origin_store, origin_position) DO NOTHING",
            )?,
            tag: connection
                .prepare("INSERT INTO event_tag (tag, position, event_type) VALUES (?, ?, ?)")?,
            tag_count: connection.prepare(
                "INSERT INTO tag_cardinality (tag, events) VALUES (?, 1) \
                 ON CONFLICT(tag) DO UPDATE SET events = events + 1",
            )?,
        })
    }

    /// Writes one event and its tags, and answers the position it was given.
    ///
    /// `None` if the log already holds an event with this origin. One that was
    /// made here has none until [`stamp`] gives it one, and is always written.
    fn insert(
        &mut self,
        event: &Event,
        origin: Option<Origin>,
        recorded_at: i64,
    ) -> rusqlite::Result<Option<i64>> {
        let event_type = event.event_type().as_str();
        let written = self.event.execute(rusqlite::params![
            event_type,
            &event.data()[..],
            event.metadata().map(|metadata| &metadata[..]),
            row::encode_tags(event.tags()),
            recorded_at,
            origin.as_ref().map(|origin| &origin.store[..]),
            origin.map(|origin| origin.position),
        ])?;
        if written == 0 {
            return Ok(None);
        }
        let position = self.connection.last_insert_rowid();
        for tag in event.tags() {
            self.tag
                .execute(rusqlite::params![tag.as_str(), position, event_type])?;
            self.tag_count.execute([tag.as_str()])?;
        }
        Ok(Some(position))
    }
}

/// Makes every row from `first` up one write group, puts the group's guard on
/// its first row, and gives each event that was made here its identity.
///
/// An event's identity is this store and the position it was given, so it can
/// only be written once the position is known. `AUTOINCREMENT` never gives a
/// position out twice, so every row from the first is this write's.
fn stamp(
    connection: &Connection,
    store_id: StoreId,
    first: Option<i64>,
    guard: Option<&[u8]>,
) -> rusqlite::Result<()> {
    connection.execute(
        "UPDATE event SET origin_position = coalesce(origin_position, position), \
         origin_store = coalesce(origin_store, ?1), write_group = ?2, \
         group_guard = CASE WHEN position = ?2 THEN ?3 END \
         WHERE position >= ?2",
        rusqlite::params![&store_id.to_bytes()[..], first, guard],
    )?;
    Ok(())
}
