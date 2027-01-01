//! Events that other stores made, written to this log: `happenstance-sync`'s
//! [`IngestStore`].
//!
//! It writes through the statements an append uses. What differs is what the
//! port asks for: an event keeps the identity and the time it came with, no
//! condition is checked, and one that is already here is skipped.
//!
//! One call is one transaction inside one call to `poll`, so what the event
//! store module says of atomicity and of a dropped future holds here too.

use std::collections::BTreeSet;

use happenstance_core::{EventId, StoreId};
use happenstance_sync::{
    Classify, FailureClass, IngestError, IngestGroup, IngestStore, Ingested, ReplicatedEvent,
    Watermark, write_group,
};
use rusqlite::{Connection, ErrorCode, Statement, TransactionBehavior};

use super::{BrowserEventStore, Origin, OverLimit, Rows, check_limits, now, stamp};
use crate::error::BrowserEventStoreError;
use crate::{row, schema};

/// Whether the log holds exactly this event under this identity. The metadata
/// is compared with `IS`, because it is the one column that may be `NULL`.
const HOLDS_THE_SAME: &str = "SELECT EXISTS (SELECT 1 FROM event \
     WHERE origin_store = ? AND origin_position = ? AND event_type = ? AND data = ? \
     AND metadata IS ? AND tags = ? AND recorded_at = ?)";

/// Whether an event was held here once and was deleted.
const WAS_REMOVED: &str =
    "SELECT EXISTS (SELECT 1 FROM event_removed WHERE origin_store = ? AND origin_position = ?)";

/// The highest position held from each store. It seeks in the index over the two
/// columns, a few times for each store there is and never once for each event.
const WATERMARK: &str = "WITH RECURSIVE origin(store) AS (\
     SELECT min(origin_store) FROM event UNION ALL \
     SELECT (SELECT min(e.origin_store) FROM event AS e WHERE e.origin_store > origin.store) \
     FROM origin WHERE origin.store IS NOT NULL) \
     SELECT store, (SELECT max(e.origin_position) FROM event AS e \
     WHERE e.origin_store = origin.store) FROM origin WHERE store IS NOT NULL";

/// The bare flavour, which is the only one this store has: it cannot leave its
/// thread.
impl IngestStore for BrowserEventStore {
    type Error = BrowserEventStoreError;

    async fn store_id(&self) -> Result<StoreId, Self::Error> {
        // The inherent method, which comes before the trait's own.
        Self::store_id(self)
    }

    async fn ingest(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<Self::Error>> {
        // The whole call is one transaction, so its limit is the whole call's.
        // Every compensation is counted, because whether one is written is not
        // known until its group has been.
        let count = groups
            .iter()
            .map(|group| group.events.len() + group.compensation.len())
            .sum();
        let events = groups.iter().flat_map(|group| {
            let shipped = group.events.iter().map(|shipped| &shipped.event);
            shipped.chain(group.compensation)
        });
        check_limits(count, events)
            .map_err(|OverLimit { limit, len }| IngestError::exceeds_store_limit(limit, len))?;

        self.with(|connection| Ok(ingest(connection, groups)))
            .map_err(IngestError::Store)?
    }

    async fn watermark(&self) -> Result<Watermark, Self::Error> {
        self.with(|connection| {
            let mut statement = connection.prepare(WATERMARK)?;
            let mut rows = statement.query([])?;
            let mut watermark = Watermark::new();
            while let Some(row) = rows.next()? {
                let store: Vec<u8> = row.get(0)?;
                watermark.advance(row::store_id(&store)?, row::position(row.get(1)?)?);
            }
            Ok(watermark)
        })
    }
}

/// What an ingest that did not fail found.
enum Outcome {
    /// Every group was written or was here already.
    Done(Ingested),
    /// An event claims an identity this store would have given it, and the
    /// store does not hold that event.
    Unheld(EventId),
}

/// Writes the groups in one transaction. Leaving without the commit rolls it
/// back.
fn ingest(
    connection: &mut Connection,
    groups: &[IngestGroup<'_>],
) -> Result<Ingested, IngestError<BrowserEventStoreError>> {
    let failed = |error: rusqlite::Error| IngestError::Store(error.into());
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| match error.sqlite_error_code() {
            // A browser has no locks. On the host another connection may have
            // one, and nothing has been written yet.
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => {
                IngestError::Busy(error.into())
            }
            _ => failed(error),
        })?;
    match write(&transaction, groups).map_err(IngestError::Store)? {
        Outcome::Unheld(id) => Err(IngestError::unheld_own_identity(id)),
        // Nothing was new. A skipped row uses up a position all the same, so a
        // commit would change the file of a log that has not changed.
        Outcome::Done(ingested) if ingested.appended == 0 => {
            transaction.rollback().map_err(failed)?;
            Ok(ingested)
        }
        Outcome::Done(ingested) => {
            transaction.commit().map_err(failed)?;
            Ok(ingested)
        }
    }
}

fn write(
    connection: &Connection,
    groups: &[IngestGroup<'_>],
) -> Result<Outcome, BrowserEventStoreError> {
    let own = schema::store_id(connection)?;
    let recorded_at = now(connection)?;
    // Before this call writes anything.
    let last_position: i64 =
        connection.query_row("SELECT coalesce(max(position), 0) FROM event", [], |row| {
            row.get(0)
        })?;
    let mut rows = Rows::new(connection)?;
    let mut held = Held::new(connection)?;
    let mut ingested = Ingested::default();
    let mut diverged = BTreeSet::new();

    for group in groups {
        let mut first = None;
        for shipped in group.events {
            let origin = Origin::try_from(shipped.id)?;
            // One that was deleted here is not taken back (SY-40).
            if held.was_removed(origin)? {
                ingested.skipped += 1;
                continue;
            }
            let mine = shipped.id.store() == own;
            let millis = shipped.recorded_at.as_millis();
            match rows.insert(&shipped.event, Some(origin), millis)? {
                // It was not here, and this store gave it its identity. So the
                // log was put back to an earlier state and not renamed (SY-38).
                Some(_) if mine => return Ok(Outcome::Unheld(shipped.id)),
                Some(position) => {
                    first.get_or_insert(position);
                    ingested.appended += 1;
                }
                // Only a compensation of this same call can be there, and it
                // hides the same fault.
                None if mine && origin.position > last_position => {
                    return Ok(Outcome::Unheld(shipped.id));
                }
                None => {
                    ingested.skipped += 1;
                    if !held.holds_the_same(shipped, origin)? {
                        diverged.insert(shipped.id);
                    }
                }
            }
        }
        // Nothing of this group was new, so its compensation is here too.
        if first.is_none() {
            continue;
        }
        for event in group.compensation {
            if rows.insert(event, None, recorded_at)?.is_some() {
                ingested.compensated += 1;
            }
        }
        let guard = encode_guard(group, first)?;
        stamp(connection, own, first, guard.as_deref())?;
    }
    ingested.diverged = diverged;
    Ok(Outcome::Done(ingested))
}

/// The guard to keep with a group, in its stored form.
fn encode_guard(
    group: &IngestGroup<'_>,
    first: Option<i64>,
) -> Result<Option<Vec<u8>>, BrowserEventStoreError> {
    let (Some(guard), Some(first)) = (group.kept_guard(), first) else {
        return Ok(None);
    };
    let first = row::position(first)?;
    write_group::encode_guard(guard)
        .map(Some)
        .map_err(|source| BrowserEventStoreError::StoredGuard { first, source })
}

impl TryFrom<EventId> for Origin {
    type Error = BrowserEventStoreError;

    /// Fails for a position past SQLite's integers. To store the largest one
    /// instead, as a search does, would make two such events the same one.
    fn try_from(id: EventId) -> Result<Self, Self::Error> {
        Ok(Self {
            store: id.store().to_bytes(),
            position: i64::try_from(id.position().get()).map_err(|_| {
                BrowserEventStoreError::OriginPositionOutOfRange {
                    position: id.position(),
                }
            })?,
        })
    }
}

/// What the log knows of an event it is offered.
struct Held<'c> {
    /// `None` where no event was ever deleted, so that a log nobody prunes is
    /// not asked about each event.
    removed: Option<Statement<'c>>,
    same: Statement<'c>,
}

impl<'c> Held<'c> {
    fn new(connection: &'c Connection) -> rusqlite::Result<Self> {
        let any: bool =
            connection.query_row("SELECT EXISTS (SELECT 1 FROM event_removed)", [], |row| {
                row.get(0)
            })?;
        Ok(Self {
            removed: any.then(|| connection.prepare(WAS_REMOVED)).transpose()?,
            same: connection.prepare(HOLDS_THE_SAME)?,
        })
    }

    fn was_removed(&mut self, origin: Origin) -> rusqlite::Result<bool> {
        let Some(removed) = &mut self.removed else {
            return Ok(false);
        };
        removed.query_row(
            rusqlite::params![&origin.store[..], origin.position],
            |row| row.get(0),
        )
    }

    /// Whether what is stored under this event's identity is this event. Two
    /// events get one identity when a log is put back to an earlier state and
    /// then appended to, and the caller has to be told (SY-42).
    fn holds_the_same(
        &mut self,
        shipped: &ReplicatedEvent,
        origin: Origin,
    ) -> rusqlite::Result<bool> {
        let event = &shipped.event;
        self.same.query_row(
            rusqlite::params![
                &origin.store[..],
                origin.position,
                event.event_type().as_str(),
                &event.data()[..],
                event.metadata().map(|metadata| &metadata[..]),
                row::encode_tags(event.tags()),
                shipped.recorded_at.as_millis(),
            ],
            |row| row.get(0),
        )
    }
}

/// What a runner should do about each way this store fails. There is no
/// wildcard, so a new one does not compile until someone decides.
impl Classify for BrowserEventStoreError {
    fn class(&self) -> FailureClass {
        match self {
            Self::Sqlite(error) => match error.sqlite_error_code() {
                // Time or the user can cure each of these, while the events
                // wait where they are.
                Some(
                    ErrorCode::DatabaseBusy
                    | ErrorCode::DatabaseLocked
                    | ErrorCode::DiskFull
                    | ErrorCode::SystemIoFailure
                    | ErrorCode::OutOfMemory,
                ) => FailureClass::Transient,
                _ => FailureClass::Stop,
            },
            // The call it met will have returned by the next attempt.
            Self::Reentered => FailureClass::Transient,
            // This one event can never be stored here, and the others can.
            Self::OriginPositionOutOfRange { .. } => FailureClass::Park,
            Self::UnsupportedSchemaVersion { .. }
            | Self::MissingIdentity
            | Self::MalformedIdentity { .. }
            | Self::InvalidPosition(_)
            | Self::UnstampedEvent { .. }
            | Self::StoredEventType(_)
            | Self::StoredTag(_)
            | Self::CorruptTags
            | Self::StoredGuard { .. }
            | Self::GroupOrder(_) => FailureClass::Stop,
        }
    }
}

#[cfg(test)]
mod tests {
    use happenstance_core::SequencePosition;
    use happenstance_sync::{Classify, FailureClass};
    use rusqlite::{Connection, ffi};

    use super::WATERMARK;
    use crate::BrowserEventStoreError;
    use crate::schema;

    /// Rejects one class for everything SQLite says: a full disk would stop a
    /// sync for good, or a damaged file would be tried again for ever.
    #[test]
    fn each_failure_says_what_to_do_about_it() {
        let sqlite = |code| {
            BrowserEventStoreError::Sqlite(rusqlite::Error::SqliteFailure(
                ffi::Error::new(code),
                None,
            ))
        };
        for (error, class) in [
            (sqlite(ffi::SQLITE_BUSY), FailureClass::Transient),
            (sqlite(ffi::SQLITE_FULL), FailureClass::Transient),
            (sqlite(ffi::SQLITE_IOERR), FailureClass::Transient),
            (sqlite(ffi::SQLITE_NOMEM), FailureClass::Transient),
            (sqlite(ffi::SQLITE_CONSTRAINT), FailureClass::Stop),
            (sqlite(ffi::SQLITE_CORRUPT), FailureClass::Stop),
            (BrowserEventStoreError::Reentered, FailureClass::Transient),
            (
                BrowserEventStoreError::OriginPositionOutOfRange {
                    position: SequencePosition::FIRST,
                },
                FailureClass::Park,
            ),
            (BrowserEventStoreError::CorruptTags, FailureClass::Stop),
        ] {
            assert_eq!(error.class(), class, "{error}");
        }
    }

    /// Rejects a `GROUP BY` over the events, which reads the whole index at the
    /// start of every sync.
    #[test]
    fn the_watermark_seeks_and_does_not_scan_the_log() {
        let mut connection = Connection::open_in_memory().expect("SQLite opens in memory");
        schema::prepare(&mut connection).expect("the tables are created");
        let mut plan = connection
            .prepare(&format!("EXPLAIN QUERY PLAN {WATERMARK}"))
            .expect("the statement prepares");
        let steps: Vec<String> = plan
            .query_map([], |row| row.get(3))
            .expect("the plan reads")
            .collect::<Result<_, _>>()
            .expect("each step reads");

        assert!(
            steps.iter().any(|step| step.starts_with("SEARCH e ")),
            "{steps:?}"
        );
        assert!(
            !steps.iter().any(|step| step.starts_with("SCAN e ")),
            "{steps:?}"
        );
    }
}
