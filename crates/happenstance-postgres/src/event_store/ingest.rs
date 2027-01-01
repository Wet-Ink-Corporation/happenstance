//! VT-10's second run: `happenstance-sync`'s ingest port, implemented for this
//! adapter over the row writer `append` already uses.
//!
//! # What is being tested
//!
//! VT-10's falsifier reads *"a store adapter cannot implement `IngestStore`
//! without duplicating append's write path"*. `happenstance-sqlite` was the
//! first run; this is the first against a store whose writers do not
//! serialise. Append and ingest write through **one** `INSERT`, migration 5's
//! `event_write`, and the rows differ only in the origin each binds: a local
//! row binds this store and its own position, a foreign row the origin the peer
//! sent. A re-delivery is a skip decided inside that `INSERT` on the origin
//! pair's partial unique index, never by a lookup ahead of it (VT-8, SY-11).
//! What is ingest-only is small enough to name:
//!
//! * `StoredOrigin`, which refuses an origin position past `i64::MAX` rather
//!   than saturating it, in `event_store.rs` behind `sync`;
//! * `event_begin_ingest`, which does before the first row what `event_append`
//!   does before its own, less the condition and plus the removal record (SY-40);
//! * the own-identity check (SY-38), which needs no lookup ahead of the write
//!   either. A claim on this store's identity that **lands** was not held. One
//!   that is **skipped** met a row, and [`HIDDEN_CLAIMS_SQL`] asks whether that
//!   row was visible in the snapshot the transaction took first: a row this
//!   call wrote, or one another transaction committed during it, was not held
//!   when the call began, and refuses the whole call;
//! * the comparison of each skipped event with the one held ([`reuse`],
//!   SY-42), one read a call and none when nothing was skipped;
//! * [`WATERMARK_SQL`], one seek of the origin index for each origin.
//!
//! No append condition is evaluated (SY-1). An ingest does take the shared locks
//! of every type and tag it carries, as an append does, so a condition another
//! writer is deciding is decided before these events land or after they have.
//!
//! # The identity
//!
//! The port is implemented on `PostgresEventStore` itself, with no wrapper,
//! because the port's [`store_id`](SendIngestStore::store_id) is `async` and
//! fallible: it reads `store_meta` on every call. Nothing is cached, on the
//! handle or anywhere else (ADR-0086 §7.1), so a re-mint is answered by the
//! next call on any handle.
//!
//! An ingest reads the identity inside its own transaction, as `append` does,
//! in the same first statement that takes the begin snapshot. So every
//! refusal that needs no identity comes before the wire, a call over a ceiling
//! or with an origin position past a `bigint` never reaches it, the
//! compensation is stamped with the row as it stands when the call runs, and
//! a missing row refuses the call with nothing written. A failed read is
//! [`IngestError::Store`].
//!
//! The tests that need no server use a store whose pool points nowhere, so a
//! refusal that must come before the wire is shown not to reach it.
//!
//! # Positions
//!
//! Every position a call could need is drawn at once, before its first row and
//! from the sequence `append` reads. So everything an ingest writes is above
//! every position allocated before the call began (SY-5). The rows of every
//! group then go in inside **one** subtransaction begun after the draw, which is
//! what ES-10's frontier needs of every writer (migration 5). Drawing per group
//! would break it: a group's rows would carry an id older than the next group's
//! draw, and a reader could pass them while a concurrent writer still held a
//! position in between (#570).
//!
//! A skipped row has consumed its position, and so has the compensation of a
//! group that landed nothing, and every row of a refused call: gaps, which the
//! specification permits.
//!
//! # Failure
//!
//! One transaction per call, so every arm of [`IngestError`] means nothing in
//! the call was written, with the one exception the port names on its
//! `Store` arm: a `COMMIT` whose reply is lost surfaces as a transient driver
//! error and may have committed. Re-delivery is a skip, so a runner's retry
//! converges (SY-11). [`IngestError::Busy`] is the server's `lock_timeout`
//! running out while the call waited for a condition or a removal in flight; a
//! server that sets none waits instead.
//!
//! A dropped `ingest` future detaches the spawned task, which may still commit,
//! as `append`'s does (ES-23). Reissuing the identical batch is safe for the
//! same reason.
//!
//! Two concurrent ingests carrying overlapping foreign events in different
//! orders can deadlock on `ON CONFLICT`'s speculative insertion. The server
//! aborts one whole with `40P01`, which classifies as transient. Batch order is
//! kept rather than sorted, so a group's local positions follow its origin's.
//!
//! # Why here, and why behind `sync`
//!
//! **Here**, as a child of `event_store`, because privacy is per module and a
//! module's private items are visible to its descendants: this reaches the
//! writer, the pool, the identity read and `on_runtime` without any of them
//! being widened. Coherence allows the impl: a foreign trait on a local type.
//!
//! **Behind `sync`**, off by default, so a consumer who never replicates
//! compiles none of it. It was `cfg(test)` while `happenstance-sync` was
//! unpublished; #108 part E turned the gate into the feature. The tests stay
//! unit tests under this module, because they reach the private writer, and
//! `tests/ingest_port.rs` holds the published impl to the port from outside.

use std::collections::HashSet;

use happenstance_core::{AppendCondition, Event, EventId, RecordedAt, StoreId};
use happenstance_sync::write_group::encode_guard;
use happenstance_sync::{
    Classify, FailureClass, IngestError, IngestGroup, Ingested, SendIngestStore, Watermark,
};
use sqlx::{Connection as _, PgPool, Postgres, Row, Transaction};

use super::writer::{self, BEGIN_READ_COMMITTED, Columns, Group, Origins};
use super::{
    PostgresEventStore, StoredOrigin, exceeded, identity_from_row, now, position_from_row, schema,
    stored_store_id,
};
use crate::error::PostgresEventStoreError;

mod removal;
mod reuse;

/// The transaction's first round trip, migration 5's `event_begin_ingest`: the
/// removal record's lock, the begin snapshot a claim on this store's identity
/// is judged against, the locks of every type and tag the call carries, this
/// store's version and identity, whether the record holds anything (SY-40),
/// and, if it does not, every position the call could need.
///
/// The snapshot is taken after the record's lock is granted, so what it sees
/// includes every removal that committed before this call could proceed.
/// `removal.rs` says why that lock's mode is `SHARE`.
pub(super) const BEGIN_SQL: &str = "SELECT version, identity, snapshot, any_removed, drawn FROM event_begin_ingest($1, $2, $3, $4)";

/// The draw on its own, for a call whose removed events had to be dropped
/// first: a removed event takes no position (SY-40).
const DRAW_SQL: &str = "SELECT event_draw($1)";

/// Of the claimed own positions the insert skipped, those whose row the begin
/// snapshot could not see: written by this call, or committed by another
/// transaction during it.
///
/// `$3::text::pg_snapshot` because the snapshot travels as `text`.
const HIDDEN_CLAIMS_SQL: &str = "SELECT origin_position FROM event \
     WHERE origin_store = $1 AND origin_position = ANY($2) \
     AND NOT pg_visible_in_snapshot(xact_id, $3::text::pg_snapshot)";

/// The highest origin position held per origin store, in one seek of the origin
/// index for each origin: the last row of all, and then the last row of the
/// origin below. A `GROUP BY` asks the same and visits every event (#702).
///
/// The `IS NOT NULL`s let the planner prove the partial index's predicate.
/// Without one it needs, it falls back to a sequential scan and a sort. In the
/// second seek `<` already says it for `origin_store`. No frontier predicate: the watermark reports what the store holds,
/// which is ES-41's reading of membership and VT-8's dedupe set.
const WATERMARK_SQL: &str = "WITH RECURSIVE origin AS (\
     (SELECT origin_store, origin_position FROM event \
     WHERE origin_store IS NOT NULL AND origin_position IS NOT NULL \
     ORDER BY origin_store DESC, origin_position DESC LIMIT 1) \
     UNION ALL \
     SELECT below.origin_store, below.origin_position FROM origin CROSS JOIN LATERAL \
     (SELECT e.origin_store, e.origin_position FROM event AS e \
     WHERE e.origin_store < origin.origin_store \
     AND e.origin_store IS NOT NULL AND e.origin_position IS NOT NULL \
     ORDER BY e.origin_store DESC, e.origin_position DESC LIMIT 1) AS below) \
     SELECT origin_store, origin_position FROM origin";

impl PostgresEventStore {
    /// The ceilings and the origin check, then one transaction on the store's
    /// runtime, which reads this store's identity first. Every refusal that
    /// needs no identity comes before the wire.
    async fn ingest_groups(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<PostgresEventStoreError>> {
        // An empty pull writes nothing, and compensation needs a landed event
        // (SY-11), so there is nothing to open a transaction for.
        if groups.iter().all(|group| group.events.is_empty()) {
            return Ok(Ingested::default());
        }

        // Against the worst case, the whole call: every foreign event and
        // every compensation, whichever of them turn out to be skips.
        let len = groups
            .iter()
            .map(|group| group.events.len() + group.compensation.len())
            .sum();
        let events = groups.iter().flat_map(|group| {
            group
                .events
                .iter()
                .map(|replicated| &replicated.event)
                .chain(group.compensation)
        });
        if let Some((limit, len)) = exceeded(len, events) {
            return Err(IngestError::exceeds_store_limit(limit, len));
        }

        // Owned, because the work crosses onto the runtime and must be
        // `'static`, as `append`'s `events.to_vec()` is. Not free: the
        // payload is `Bytes`, a refcount bump, but the event type and each
        // tag are `Cow`s, so cloning one built from owned strings allocates
        // for the type, the tag slice and every tag: `t + 2` for `t` tags
        // (`experiments/event-clone-allocations/README.md`).
        let owned = groups
            .iter()
            .map(OwnedGroup::try_from_group)
            .collect::<Result<Vec<_>, _>>()
            .map_err(IngestError::Store)?;
        let recorded_at = now();
        // Apart from the read inside the transaction, because that one comes
        // after a lock on a table an old enough schema does not have.
        self.require_schema().await.map_err(IngestError::Store)?;
        let pool = self.pool.clone();
        let outcome = self
            .on_runtime(ingest_in_transaction(pool, owned, recorded_at))
            .await
            .map_err(|error| match error {
                PostgresEventStoreError::Driver(source) if writer::is_lock_timeout(&source) => {
                    IngestError::Busy(PostgresEventStoreError::Driver(source))
                }
                error => IngestError::Store(error),
            })?;
        match outcome {
            Outcome::Ingested(ingested) => Ok(ingested),
            Outcome::UnheldOwnIdentity(id) => Err(IngestError::unheld_own_identity(id)),
        }
    }

    /// The highest origin position held from each origin store, this store's
    /// own included. One seek of the origin index for each, nothing cached.
    async fn origin_watermark(&self) -> Result<Watermark, PostgresEventStoreError> {
        self.require_schema().await?;
        let pool = self.pool.clone();
        let rows: Vec<(Vec<u8>, i64)> = self
            .on_runtime(async move {
                sqlx::query_as(WATERMARK_SQL)
                    .fetch_all(&pool)
                    .await
                    .map_err(PostgresEventStoreError::from)
            })
            .await?;
        let mut watermark = Watermark::new();
        for (store, highest) in rows {
            watermark.advance(stored_store_id(&store)?, position_from_row(highest)?);
        }
        Ok(watermark)
    }
}

// The `Send` flavour, as `PostgresEventStore`'s `SendEventStore` is, and only
// that name in scope here (constraint 4): `trait_variant` derives the bare
// one, which the tests bind on.
#[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
impl SendIngestStore for PostgresEventStore {
    // The bare adapter error, as `happenstance-sqlite`'s spike: the port's
    // `IngestError` carries capacity and the unheld identity in arms of its own.
    type Error = PostgresEventStoreError;

    /// The identity `store_meta` holds, read on every call. Nothing is
    /// cached (ADR-0086), so a re-mint is answered by the next call on any
    /// handle, clones included.
    async fn store_id(&self) -> Result<StoreId, Self::Error> {
        // The inherent read, which needs no feature (#485).
        PostgresEventStore::store_id(self).await
    }

    async fn ingest(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<Self::Error>> {
        self.ingest_groups(groups).await
    }

    async fn watermark(&self) -> Result<Watermark, Self::Error> {
        self.origin_watermark().await
    }
}

/// SY-36's class for each way this adapter fails.
///
/// Exhaustive over this crate's own enum, with no wildcard, so a new variant
/// does not compile until somebody decides its class. A driver failure is
/// transient when the server aborted or never started the work and time or an
/// operator cures it: the network, the pool, a serialisation failure, a
/// deadlock, a lock timeout, an administrator's shutdown, or exhausted
/// resources. Every other
/// driver failure, and every decoding variant, fails the same way again.
#[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
impl Classify for PostgresEventStoreError {
    fn class(&self) -> FailureClass {
        match self {
            Self::Driver(error) if transient_driver_failure(error) => FailureClass::Transient,
            // A cancelled task did not run; a panicked one would again.
            Self::Worker(error) if error.is_cancelled() => FailureClass::Transient,
            // Past a `bigint`, so it can never land here, and the rest of the
            // batch can: VT-25's "park it".
            Self::OriginPositionOutOfRange { .. } => FailureClass::Park,
            Self::Driver(_)
            | Self::Worker(_)
            | Self::PositionOutOfRange { .. }
            | Self::EventType(_)
            | Self::Tag(_)
            | Self::MissingIdentity
            | Self::MalformedIdentity { .. }
            | Self::UnstampedEvent { .. }
            | Self::NoRuntime
            | Self::UnreadableTransactionId
            // A guard the codec refuses, or stored write groups the page
            // builder refuses: the same read or write fails the same way.
            | Self::StoredGuard { .. }
            | Self::GroupOrder(_)
            // A deployment's to put right, not a retry's.
            | Self::UnsupportedSchemaVersion { .. }
            | Self::SchemaNeedsMigration { .. }
            | Self::ForeignEventTable { .. } => FailureClass::Stop,
        }
    }
}

/// Whether waiting can cure a driver failure.
fn transient_driver_failure(error: &sqlx::Error) -> bool {
    match error {
        sqlx::Error::Database(database) => {
            database.code().as_deref().is_some_and(transient_sqlstate)
        }
        sqlx::Error::Io(_) | sqlx::Error::PoolTimedOut => true,
        // `sqlx::Error` is foreign and `#[non_exhaustive]`, so this is a
        // wildcard over its variants only: a closed pool, a protocol or TLS
        // failure, a decode error.
        _ => false,
    }
}

/// Connection exceptions (`08`), insufficient resources (`53`), a
/// serialisation failure, a deadlock, a lock not granted within the session's
/// `lock_timeout` (`55P03`: an ingest and a removal wait for each other on the
/// removal record, SY-40), and the three operator interventions
/// (`57P01`–`57P03`). Matched on the code rather than by a variant per code.
fn transient_sqlstate(code: &str) -> bool {
    code.starts_with("08")
        || code.starts_with("53")
        || matches!(
            code,
            "40001" | "40P01" | "55P03" | "57P01" | "57P02" | "57P03"
        )
}

/// One group, owned so it can cross onto the runtime.
struct OwnedGroup {
    /// The foreign events still to insert: every one the peer sent, less any
    /// whose identity the store has recorded as removed (SY-40).
    events: Vec<ForeignEvent>,
    /// How many foreign events the peer sent in this group, so an event
    /// dropped as removed is counted as skipped.
    offered: usize,
    compensation: Vec<Event>,
    /// The origin's condition, stored with the group (#420) and never
    /// evaluated (SY-1).
    guard: Option<AppendCondition>,
}

impl OwnedGroup {
    /// Copies `group`, checking each origin once.
    ///
    /// # Errors
    ///
    /// `OriginPositionOutOfRange` for the first origin position past
    /// `i64::MAX`.
    fn try_from_group(group: &IngestGroup<'_>) -> Result<Self, PostgresEventStoreError> {
        let events = group
            .events
            .iter()
            .map(|replicated| {
                Ok(ForeignEvent {
                    id: replicated.id,
                    origin: StoredOrigin::try_from(replicated.id)?,
                    recorded_at: replicated.recorded_at,
                    event: replicated.event.clone(),
                })
            })
            .collect::<Result<_, PostgresEventStoreError>>()?;
        Ok(Self {
            events,
            offered: group.events.len(),
            compensation: group.compensation.to_vec(),
            // Cloned out of the borrowed group for the reason the events are:
            // the work crosses onto the runtime and must be `'static`, and the
            // store keeps it: only a position-free guard, since one carrying
            // `after` is refused, not kept (SY-6).
            guard: group.kept_guard().cloned(),
        })
    }

    /// How many positions this group could take.
    fn slots(&self) -> usize {
        self.events.len().saturating_add(self.compensation.len())
    }

    /// Every event this group could write.
    fn all_events(&self) -> impl Iterator<Item = &Event> {
        self.events
            .iter()
            .map(|foreign| &foreign.event)
            .chain(&self.compensation)
    }

    /// The guard as it is stored on the group's first row, at `first` or above.
    ///
    /// # Errors
    ///
    /// [`StoredGuard`](PostgresEventStoreError::StoredGuard) if it does not
    /// encode.
    fn stored_guard(&self, first: i64) -> Result<Option<Vec<u8>>, PostgresEventStoreError> {
        match self.guard.as_ref().map(encode_guard).transpose() {
            Ok(stored) => Ok(stored),
            Err(source) => Err(PostgresEventStoreError::StoredGuard {
                first: position_from_row(first)?,
                source,
            }),
        }
    }
}

/// A foreign event, its origin already in the schema's shape.
struct ForeignEvent {
    id: EventId,
    origin: StoredOrigin,
    recorded_at: RecordedAt,
    event: Event,
}

/// What the transaction decided, before it is mapped onto the port's error.
enum Outcome {
    /// Committed.
    Ingested(Ingested),
    /// Rolled back: the first claim on this store's identity it did not hold.
    UnheldOwnIdentity(EventId),
}

/// One ingest: every group, in order, in one transaction.
async fn ingest_in_transaction(
    pool: PgPool,
    mut groups: Vec<OwnedGroup>,
    recorded_at: RecordedAt,
) -> Result<Outcome, PostgresEventStoreError> {
    // The level is named, because the write functions' snapshots are right at
    // this one only, and a database may default to another.
    let mut transaction = pool.begin_with(BEGIN_READ_COMMITTED).await?;

    // First, so the snapshot is the call's begin snapshot, taken under the
    // record's lock, and so a store with no identity refuses before anything
    // is written. The transaction is dropped uncommitted on either `?`.
    let begun = match begin(&mut transaction, &groups).await {
        Ok(begun) => begun,
        Err(error) => {
            // Ended first: the connection goes back to the pool, which may
            // hold no other for the question `explain` asks.
            transaction.rollback().await?;
            return Err(schema::explain(&pool, error).await);
        }
    };
    schema::require(begun.version)?;
    let own = identity_from_row(begun.identity)?;

    // A recorded identity is dropped before any position is drawn for it
    // (SY-40), and only a store that ever recorded one pays for the lookup.
    if begun.any_removed {
        removal::drop_removed(&mut transaction, &mut groups).await?;
    }
    let drawn: Vec<i64> = match begun.drawn {
        Some(drawn) => drawn,
        None => {
            sqlx::query_scalar(DRAW_SQL)
                .bind(wanted(&groups))
                .fetch_one(&mut *transaction)
                .await?
        }
    };

    // After the draw and around every row, whichever group it belongs to: see
    // the module docs.
    let mut savepoint = transaction.begin().await?;
    let written = write_groups(
        &mut savepoint,
        &groups,
        &Call {
            own,
            began: &begun.snapshot,
            recorded_at,
        },
        &drawn,
    )
    .await?;
    if matches!(written, Outcome::UnheldOwnIdentity(_)) {
        // Explicitly, not by drop. Dropping only queues the `ROLLBACK`, and
        // until the pool flushes it this transaction's id holds the frontier
        // back, so the caller's next read could miss rows.
        savepoint.rollback().await?;
        transaction.rollback().await?;
    } else {
        savepoint.commit().await?;
        transaction.commit().await?;
    }
    Ok(written)
}

/// `event_begin_ingest`'s row, undecoded.
struct Begun {
    version: Option<Vec<u8>>,
    identity: Option<Vec<u8>>,
    snapshot: String,
    any_removed: bool,
    drawn: Option<Vec<i64>>,
}

/// Sends [`BEGIN_SQL`] for everything `groups` carries.
async fn begin(
    transaction: &mut Transaction<'static, Postgres>,
    groups: &[OwnedGroup],
) -> Result<Begun, sqlx::Error> {
    let (types, tags) = groups
        .iter()
        .flat_map(OwnedGroup::all_events)
        .collect::<Columns<'_>>()
        .into_names();
    let row = sqlx::query(BEGIN_SQL)
        .bind(schema::REQUIRED)
        .bind(types)
        .bind(tags)
        .bind(wanted(groups))
        .fetch_one(&mut **transaction)
        .await?;
    // `any_removed` is NULL only when the version or the identity is not one
    // this build writes to, and those are looked at first.
    let any_removed: Option<bool> = row.try_get("any_removed")?;
    Ok(Begun {
        version: row.try_get("version")?,
        identity: row.try_get("identity")?,
        snapshot: row.try_get("snapshot")?,
        any_removed: any_removed.unwrap_or(false),
        drawn: row.try_get("drawn")?,
    })
}

/// How many positions `groups` could take between them. The batch ceiling was
/// checked before the wire, so this saturates at nothing.
fn wanted(groups: &[OwnedGroup]) -> i32 {
    let slots = groups.iter().map(OwnedGroup::slots).sum::<usize>();
    i32::try_from(slots).unwrap_or(i32::MAX)
}

/// What every group of one call is written under.
struct Call<'c> {
    /// This store's identity, as the call's first round trip read it.
    own: StoreId,
    /// The snapshot the call began with, which a claim is judged against.
    began: &'c str,
    recorded_at: RecordedAt,
}

/// Writes every group in order, each at its own share of `drawn`: a slot for
/// each foreign event and then one for each compensation, so a group's
/// compensation sits above its foreign rows (SY-2).
async fn write_groups(
    savepoint: &mut Transaction<'_, Postgres>,
    groups: &[OwnedGroup],
    call: &Call<'_>,
    drawn: &[i64],
) -> Result<Outcome, PostgresEventStoreError> {
    let mut slots = drawn.iter().copied();
    let mut ingested = Ingested::default();
    // Every skip of the call, compared once at the end (SY-42).
    let mut skipped = Vec::new();
    for group in groups {
        let foreign: Vec<i64> = slots.by_ref().take(group.events.len()).collect();
        let local: Vec<i64> = slots.by_ref().take(group.compensation.len()).collect();

        let landed = write_foreign(savepoint, group, &foreign).await?;
        if let Some(id) = unheld_claim(savepoint, call, &group.events, &landed.ids).await? {
            return Ok(Outcome::UnheldOwnIdentity(id));
        }
        ingested.appended += landed.ids.len();
        // A duplicate inside one call lands once and counts as a skip, and so
        // does an event dropped as removed (SY-40).
        ingested.skipped += group.offered.saturating_sub(landed.ids.len());
        skipped.extend(reuse::skipped(&group.events, &landed.ids));

        // Only for a group that landed something (SY-11): the first delivery
        // of a re-delivered group already wrote its compensation, and its
        // write group.
        if let Some(first) = landed.first {
            write_compensation(savepoint, call, &group.compensation, &local, first).await?;
            ingested.compensated += group.compensation.len();
        }
    }
    ingested.diverged = reuse::diverged(savepoint, &skipped).await?;
    Ok(Outcome::Ingested(ingested))
}

/// What one group's foreign insert wrote.
#[derive(Debug, Default)]
struct Landed {
    /// The origin identities that landed; the rest were skips.
    ids: HashSet<EventId>,
    /// The lowest position a row landed at, which names the group: not the
    /// lowest drawn, because a skipped row burned its position (#420, I-2).
    first: Option<i64>,
}

/// Writes one group's foreign events at `drawn`, returning what landed.
async fn write_foreign(
    savepoint: &mut Transaction<'_, Postgres>,
    group: &OwnedGroup,
    drawn: &[i64],
) -> Result<Landed, PostgresEventStoreError> {
    let Some(&lowest) = drawn.first() else {
        return Ok(Landed::default());
    };
    let columns: Columns<'_> = group.events.iter().map(|foreign| &foreign.event).collect();
    let origins = Origins {
        stores: group
            .events
            .iter()
            .map(|foreign| foreign.origin.store.to_bytes())
            .collect(),
        positions: group
            .events
            .iter()
            .map(|foreign| foreign.origin.position)
            .collect(),
        recorded_at: group
            .events
            .iter()
            .map(|foreign| foreign.recorded_at.as_millis())
            .collect(),
    };
    let named_by = Group::Landing(group.stored_guard(lowest)?);
    let landed = writer::write(savepoint, drawn, &columns, &origins, named_by).await?;
    let at: HashSet<i64> = landed.iter().copied().collect();
    Ok(Landed {
        ids: group
            .events
            .iter()
            .zip(drawn)
            .filter(|(_, position)| at.contains(position))
            .map(|(foreign, _)| foreign.id)
            .collect(),
        first: landed.first().copied(),
    })
}

/// Writes one group's compensation as local rows, minted here, at `drawn` and
/// in the write group `first`.
///
/// # Errors
///
/// The driver's error, and a protocol error if a row was skipped: an own
/// identity that already sits at a position just drawn must fail the call, and
/// not pass for a re-delivery.
async fn write_compensation(
    savepoint: &mut Transaction<'_, Postgres>,
    call: &Call<'_>,
    compensation: &[Event],
    drawn: &[i64],
    first: i64,
) -> Result<(), PostgresEventStoreError> {
    if compensation.is_empty() {
        return Ok(());
    }
    let columns: Columns<'_> = compensation.iter().collect();
    let origins = Origins {
        stores: vec![call.own.to_bytes(); drawn.len()],
        positions: drawn.to_vec(),
        recorded_at: vec![call.recorded_at.as_millis(); drawn.len()],
    };
    let landed = writer::write(savepoint, drawn, &columns, &origins, Group::Named(first)).await?;
    if landed.len() == compensation.len() {
        Ok(())
    } else {
        Err(PostgresEventStoreError::Driver(sqlx::Error::Protocol(
            "the log already holds an event under an identity it has just minted".to_owned(),
        )))
    }
}

/// The first claim on this store's identity in `events` that it did not hold
/// when the call began, in the group's order.
///
/// A claim that landed was not held. A claim that was skipped met a row, and
/// that row was held only if the begin snapshot could see it. A call with no
/// claim asks the server nothing.
async fn unheld_claim(
    savepoint: &mut Transaction<'_, Postgres>,
    call: &Call<'_>,
    events: &[ForeignEvent],
    landed: &HashSet<EventId>,
) -> Result<Option<EventId>, PostgresEventStoreError> {
    let own = call.own;
    let skipped: Vec<i64> = events
        .iter()
        .filter(|foreign| foreign.id.store() == own && !landed.contains(&foreign.id))
        .map(|foreign| foreign.origin.position)
        .collect();
    let hidden: HashSet<i64> = if skipped.is_empty() {
        HashSet::new()
    } else {
        sqlx::query_scalar::<Postgres, i64>(HIDDEN_CLAIMS_SQL)
            .bind(own.to_bytes().to_vec())
            .bind(skipped)
            .bind(call.began)
            .fetch_all(&mut **savepoint)
            .await?
            .into_iter()
            .collect()
    };
    Ok(events
        .iter()
        .filter(|foreign| foreign.id.store() == own)
        .find(|foreign| landed.contains(&foreign.id) || hidden.contains(&foreign.origin.position))
        .map(|foreign| foreign.id))
}

// The whole file is behind `sync`, through its declaration in
// `event_store.rs`, so these are `cfg(all(test, feature = "sync"))`: the gate's
// `--all-features` and the live job's `--all-features --lib` run them.
#[cfg(test)]
mod tests;
