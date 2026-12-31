//! VT-10's second run: `happenstance-sync`'s ingest port, implemented for this
//! adapter over the row writer `append` already uses.
//!
//! # What is being tested
//!
//! VT-10's falsifier reads *"a store adapter cannot implement `IngestStore`
//! without duplicating append's write path"*. `happenstance-sqlite` was the
//! first run; this is the first against a store whose writers do not
//! serialise. Append and ingest send **one** `INSERT` text, built by
//! `event_store::insert_statement`, and the rows differ only in the origin
//! each binds: a local row binds this store and its own position, a foreign
//! row the origin the peer sent. What is ingest-only is small enough to name:
//!
//! * the `Origin::Foreign` arm of the writer and `StoredOrigin`, which refuses
//!   an origin position past `i64::MAX` rather than saturating it, in
//!   `event_store.rs` behind `sync`;
//! * [`CONFLICT_CLAUSE`], appended to the foreign rows' statement, so a
//!   re-delivery is a skip decided inside the `INSERT` on the origin pair's
//!   partial unique index, never by a lookup ahead of it (VT-8, SY-11);
//! * the own-identity check (SY-38), which needs no lookup ahead of the write
//!   either. A claim on this store's identity that **lands** was not held. One
//!   that is **skipped** met a row, and [`HIDDEN_CLAIMS_SQL`] asks whether that
//!   row was visible in the snapshot the transaction took first: a row this
//!   call wrote, or one another transaction committed during it, was not held
//!   when the call began, and refuses the whole call;
//! * the comparison of each skipped event with the one held ([`reuse`],
//!   SY-42), one read a call and none when nothing was skipped;
//! * [`WATERMARK_SQL`], one `GROUP BY` over the origin index.
//!
//! No append condition is evaluated (SY-1), and the transaction runs at the
//! pool's default `READ COMMITTED`, as an unconditional append does.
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
//! Every position an ingest takes comes from `nextval('event_position_seq')`
//! inside its transaction, the sequence `append` reads. So everything an
//! ingest writes is above every position allocated before the call began
//! (SY-5), and ingested rows get their `xact_id` from the same column default
//! as appended ones, so ES-10's frontier treats them alike. A skipped row has
//! consumed its position, and so has every row of a refused call: gaps, which
//! the specification permits.
//!
//! # Failure
//!
//! One transaction per call, so every arm of [`IngestError`] means nothing in
//! the call was written, with the one exception the port names on its
//! `Store` arm: a `COMMIT` whose reply is lost surfaces as a transient driver
//! error and may have committed. Re-delivery is a skip, so a runner's retry
//! converges (SY-11). [`IngestError::Busy`] is never produced: ingest takes no
//! write lock and has no serialisation retry to exhaust.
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
use happenstance_sync::{
    Classify, FailureClass, IngestError, IngestGroup, Ingested, SendIngestStore, Watermark,
};
use sqlx::{Executor, PgPool, Postgres, Row, Transaction};

use super::{
    NewRow, Origin, PostgresEventStore, ROW_PARAMETERS, StoredOrigin, allocate_positions, exceeded,
    identity_from_row, insert_statement, now, position_from_row, schema, stored_store_id,
    write_group,
};
use crate::error::PostgresEventStoreError;

mod removal;
mod reuse;

/// Appended to `insert_statement` for foreign rows.
///
/// The `WHERE` repeats the partial index's predicate, without which Postgres
/// cannot infer `event_origin_idx` and refuses the statement. A conflict on any
/// other constraint still raises. `RETURNING` names the rows that landed, so
/// the rows that did not are the skips, and the positions they landed at, so
/// the group can be named by the lowest of them (#420, I-2).
const CONFLICT_CLAUSE: &str = " ON CONFLICT (origin_store, origin_position) \
     WHERE origin_store IS NOT NULL AND origin_position IS NOT NULL DO NOTHING \
     RETURNING origin_store, origin_position, position";

/// The transaction's first round trip: the removal record's lock, then this
/// store's identity, the begin snapshot a claim on that identity is judged
/// against, and whether the record holds anything (SY-40).
///
/// Two statements in one simple-protocol batch, sent with `sqlx::raw_sql`
/// because neither binds anything, so the lock costs no round trip of its own.
/// `LOCK` takes no snapshot, so the `SELECT`'s is still the transaction's
/// first, and it is taken after the lock is granted: it sees every removal
/// that committed before this call could proceed. `removal.rs` says why the
/// mode is `SHARE`.
///
/// One `SELECT`, so the identity read and the record's emptiness cost nothing
/// beyond it. The snapshot is taken on every call, though only a call that
/// carries a claim reads it: in the same statement it is free.
///
/// Always exactly one row: the identity is a scalar subquery, NULL when the
/// meta row is gone, so it decodes through the one decoder an append and the
/// port's `store_id` use.
const FIRST_ROUND_TRIP_SQL: &str = "LOCK TABLE event_removed IN SHARE MODE; \
     SELECT (SELECT v FROM store_meta WHERE k = 'store_id'), \
     pg_current_snapshot()::text, EXISTS (SELECT 1 FROM event_removed), \
     (SELECT v FROM store_meta WHERE k = 'schema_version')";

/// Of the claimed own positions the insert skipped, those whose row the begin
/// snapshot could not see: written by this call, or committed by another
/// transaction during it.
///
/// `$3::text::pg_snapshot` because the snapshot travels as `text`.
const HIDDEN_CLAIMS_SQL: &str = "SELECT origin_position FROM event \
     WHERE origin_store = $1 AND origin_position = ANY($2) \
     AND NOT pg_visible_in_snapshot(xact_id, $3::text::pg_snapshot)";

/// The highest origin position held per origin store.
///
/// Both `IS NOT NULL`s are load-bearing: without the second the planner cannot
/// prove the partial index's predicate, and falls back to a sequential scan
/// and a sort. No frontier predicate: the watermark reports what the store
/// holds, which is ES-41's reading of membership and VT-8's dedupe set.
const WATERMARK_SQL: &str = "SELECT origin_store, max(origin_position) FROM event \
     WHERE origin_store IS NOT NULL AND origin_position IS NOT NULL GROUP BY origin_store";

/// The extended query protocol's parameter count is an `int16`.
const MAX_BIND_PARAMETERS: usize = 65_535;

// No statement here ever needs chunking: the ceilings refuse a call over the
// batch limit before the wire, and a full batch binds well under the protocol's
// limit. Checked at compile time, so it adds no runtime panic.
const _: () =
    assert!(PostgresEventStore::MAX_EVENTS_PER_BATCH * ROW_PARAMETERS <= MAX_BIND_PARAMETERS);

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
            .map_err(IngestError::Store)?;
        match outcome {
            Outcome::Ingested(ingested) => Ok(ingested),
            Outcome::UnheldOwnIdentity(id) => Err(IngestError::unheld_own_identity(id)),
        }
    }

    /// The highest origin position held from each origin store, this store's
    /// own included. One `GROUP BY` over the origin index, nothing cached.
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
/// (`57P01`–`57P03`). Matched on the code, as `is_serialisation_failure` is,
/// rather than by a variant per code.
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
}

/// A foreign event, its origin already in the schema's shape.
struct ForeignEvent {
    id: EventId,
    origin: StoredOrigin,
    recorded_at: RecordedAt,
    event: Event,
}

impl ForeignEvent {
    /// The row the shared writer inserts for this event.
    fn row(&self) -> NewRow<'_> {
        NewRow {
            event: &self.event,
            origin: Origin::Foreign(self.origin),
            recorded_at: self.recorded_at,
        }
    }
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
    let mut transaction = pool.begin().await?;

    // First, so the snapshot is the call's begin snapshot, taken under the
    // record's lock, and so a store with no identity refuses before anything
    // is written. The transaction is dropped uncommitted on that `?`. The
    // simple protocol answers in text, which the three decoders accept.
    //
    // Through `Executor::fetch_one`, whose future is boxed, rather than
    // `RawSql::fetch_one`, an `async fn` generic over the executor's lifetime:
    // the compiler cannot prove that one's future `Send` for every lifetime,
    // which `on_runtime`'s spawn needs.
    let connection: &mut sqlx::PgConnection = &mut transaction;
    let first = connection
        .fetch_one(sqlx::raw_sql(FIRST_ROUND_TRIP_SQL))
        .await?;
    let stored: Option<Vec<u8>> = first.try_get(0)?;
    let snapshot: String = first.try_get(1)?;
    let any_removed: bool = first.try_get(2)?;
    schema::require(first.try_get(3)?)?;
    let own = identity_from_row(stored)?;

    // A recorded identity is dropped before any position is drawn for it
    // (SY-40), and only a store that ever recorded one pays for the lookup.
    if any_removed {
        removal::drop_removed(&mut transaction, &mut groups).await?;
    }

    // Only a call that carries a claim runs the claim check, and it is never
    // run without the begin snapshot.
    let claims = groups
        .iter()
        .flat_map(|group| &group.events)
        .any(|foreign| foreign.id.store() == own);
    let began = claims.then_some(snapshot);

    let mut ingested = Ingested::default();
    // Every skip of the call, compared once at the end (SY-42).
    let mut skipped = Vec::new();
    for group in &groups {
        let landed = insert_foreign(&mut transaction, own, &group.events).await?;
        if let Some(began) = &began
            && let Some(id) =
                unheld_claim(&mut transaction, own, &group.events, &landed.ids, began).await?
        {
            // Explicitly, not by drop. Dropping only queues the `ROLLBACK`,
            // and until the pool flushes it this transaction's id holds the
            // frontier back, so the caller's next read could miss rows.
            transaction.rollback().await?;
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
        if let Some(first) = landed.positions.iter().copied().min() {
            // Named by the lowest row it wrote, not the lowest position it
            // drew: a skipped row burned its position (#420, I-2).
            write_group::stamp(
                &mut transaction,
                first,
                &landed.positions,
                group.guard.as_ref(),
            )
            .await?;
            insert_compensation(
                &mut transaction,
                own,
                &group.compensation,
                recorded_at,
                first,
            )
            .await?;
            ingested.compensated += group.compensation.len();
        }
    }

    ingested.diverged = reuse::diverged(&mut transaction, &skipped).await?;

    transaction.commit().await?;
    Ok(Outcome::Ingested(ingested))
}

/// What one group's foreign insert wrote.
#[derive(Debug, Default)]
struct Landed {
    /// The origin identities that landed; the rest were skips.
    ids: HashSet<EventId>,
    /// The local positions they landed at, which name and stamp the group.
    positions: Vec<i64>,
}

/// Inserts one group's foreign events under the conflict clause, returning
/// what landed.
///
/// The rows go in with no write group: which of them land is known only from
/// the clause's `RETURNING`, and the group is named by the lowest that did,
/// so [`write_group::stamp`] records it afterwards.
async fn insert_foreign(
    transaction: &mut Transaction<'static, Postgres>,
    own: StoreId,
    events: &[ForeignEvent],
) -> Result<Landed, PostgresEventStoreError> {
    // A `VALUES` list cannot be empty.
    if events.is_empty() {
        return Ok(Landed::default());
    }
    let positions = allocate_positions(transaction, events.len()).await?;
    let returned: Vec<(Vec<u8>, i64, i64)> = foreign_statement(own, events, &positions)
        .build_query_as()
        .fetch_all(&mut **transaction)
        .await?;
    let mut landed = Landed {
        ids: HashSet::with_capacity(returned.len()),
        positions: Vec::with_capacity(returned.len()),
    };
    for (store, origin, position) in returned {
        landed.ids.insert(EventId::new(
            stored_store_id(&store)?,
            position_from_row(origin)?,
        ));
        landed.positions.push(position);
    }
    Ok(landed)
}

/// Inserts one group's compensation as local rows, minted here and stamped
/// `recorded_at`, after the group's foreign rows (SY-2), in the group's write
/// group `first`.
///
/// No conflict clause: a collision here would mean an own identity already
/// sits at a fresh sequence value, which must raise rather than skip. Its
/// positions are drawn after the foreign rows', from the same sequence, so
/// `first` stays the group's lowest.
async fn insert_compensation(
    transaction: &mut Transaction<'static, Postgres>,
    own: StoreId,
    compensation: &[Event],
    recorded_at: RecordedAt,
    first: i64,
) -> Result<(), PostgresEventStoreError> {
    // A `VALUES` list cannot be empty.
    if compensation.is_empty() {
        return Ok(());
    }
    let positions = allocate_positions(transaction, compensation.len()).await?;
    let rows = compensation.iter().map(|event| NewRow {
        event,
        origin: Origin::Local,
        recorded_at,
    });
    insert_statement(own, rows, &positions, Some(first))
        .build()
        .execute(&mut **transaction)
        .await?;
    Ok(())
}

/// The statement [`insert_foreign`] sends: append's `INSERT`, over the foreign
/// rows, with [`CONFLICT_CLAUSE`] appended and nothing else changed. The rows
/// bind no write group; see [`insert_foreign`].
fn foreign_statement(
    own: StoreId,
    events: &[ForeignEvent],
    positions: &[i64],
) -> sqlx::QueryBuilder<'static, Postgres> {
    let mut statement =
        insert_statement(own, events.iter().map(ForeignEvent::row), positions, None);
    statement.push(CONFLICT_CLAUSE);
    statement
}

/// The first claim on `own` in `events` that this store did not hold when the
/// transaction began, in the group's order.
///
/// A claim that landed was not held. A claim that was skipped met a row, and
/// that row was held only if the begin snapshot `began` could see it.
async fn unheld_claim(
    transaction: &mut Transaction<'static, Postgres>,
    own: StoreId,
    events: &[ForeignEvent],
    landed: &HashSet<EventId>,
    began: &str,
) -> Result<Option<EventId>, PostgresEventStoreError> {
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
            .bind(began)
            .fetch_all(&mut **transaction)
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
