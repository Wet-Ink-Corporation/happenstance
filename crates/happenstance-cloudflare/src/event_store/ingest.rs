//! VT-10's fourth run: `happenstance-sync`'s ingest port, implemented for the
//! Durable Object over the row writer `append` already uses.
//!
//! # What is being tested
//!
//! VT-10's falsifier reads *"a store adapter cannot implement `IngestStore`
//! without duplicating append's write path"*. SQLite ran it over a store that
//! serialises its writers, Postgres over one that does not, and Neon over one
//! with no connection; this is the run on the workspace's only `!Send` store.
//! A foreign row goes in through `append`'s own `INSERT`, byte for byte
//! (`CloudflareEventStore::insert_row`), and gets its foreign identity the way
//! an appended row gets its local one: through the `origin_position IS NULL`
//! marker. A group's compensation goes through `write_rows`, append's writer,
//! whole. What is ingest-only is small enough to name:
//!
//! * the foreign stamp, [`stamp_foreign_sql`], an `UPDATE OR IGNORE` whose
//!   `RETURNING` row says whether the stamp landed: `UNIQUE (origin_store,
//!   origin_position)` refuses a held identity, and SQLite skips the row. It
//!   also names the row's write group, the group's first landed row, and puts
//!   the group's guard on that row (#420, SY-39);
//! * a skipped event's comparison with the one held, [`holds_the_same_sql`]
//!   (SY-42), and the discard of its staged row, [`discard_staged_sql`];
//! * the own-identity check (SY-38), decided by the stamp's outcome and the
//!   head read once as the call's first read, with no lookup ahead of it;
//! * the removal record's probe (SY-40, `removal::Probe`), which drops an
//!   event whose identity the record's trigger holds before append's `INSERT`
//!   stages it, so it is a skip and never that refusal. One `EXISTS` per call
//!   when the record is empty, a point lookup per event when it is not;
//! * one `transactionSync` per call (below);
//! * the watermark, [`watermark_sql`], a few seeks an origin in its index.
//!
//! No append condition is evaluated (SY-1).
//!
//! # Why a transaction here, and not in `append`
//!
//! `append`'s all-or-none rests on one statement, the identity `UPDATE` at the
//! end of the batch (`STAMPED`). An ingest cannot be carried that way: whether
//! each foreign row lands, whether a group's compensation is written (SY-11:
//! only if one of its foreign rows landed) and whether the call is refused
//! (SY-38: only if a claim landed) are all decided by the outcomes of the
//! stamps, and no single statement can depend on its own rows' outcomes. A
//! lookup ahead of the stamp is what ADR-0098 item 2 and VT-8 rule out, and two
//! stamps with a compensating undo is the `PartialBatch` shape ES-18 made this
//! crate repent of. So each non-empty call runs inside the platform's own
//! synchronous transaction, `ctx.storage.transactionSync`, which rolls back
//! every statement, the `AUTOINCREMENT` counter included, when the callback
//! throws: so every arm of [`IngestError`] means nothing in the call was
//! written, and a refused call leaves the next positions dense.
//!
//! The one exception is a commit that throws after the callback returned
//! (`Settled::Primitive`): the outcome is then uncertain, the call fails
//! `Stop`, and a re-delivery converges, because it is a skip (SY-11).
//!
//! # Why a wrapper, and not an impl on `CloudflareEventStore`
//!
//! For the transaction seam, not for the identity: since part E0 `store_id`
//! reads `store_meta` on every call, as `append` does, so no identity is cached
//! here and a re-mint on any handle reaches this one. The seam is the storage
//! object `transactionSync` lives on, which `CloudflareEventStore` is not built
//! from (it holds only `SqlStorage`). An `Option` field on the published struct
//! would make "an ingest store that cannot transact" representable; a wrapper
//! whose only constructors take the object's `DurableObjectState` does not
//! (API-02). The constructors check the state's `storage` for the function (the
//! owner's D5 **B**, #108 part E), and each call goes through `worker`'s typed
//! binding of it (#556).
//!
//! # Cancellation, and `Busy`
//!
//! **A dropped `ingest` future has already committed or rolled back.** The
//! body awaits nothing (`ingest_groups` is a plain `fn`), so a future polled
//! once has run to completion, which is `event_store`'s `# Cancellation` answer
//! for `append` (ES-23). Re-delivery is a skip, so reissuing the identical batch
//! is precisely safe (ES-24's shape).
//!
//! **`IngestError::Busy` is never produced.** A Durable Object is a
//! single-threaded actor with no other writer, for the reason
//! `CloudflareEventStoreError`'s `# Why this store never reports
//! AppendError::Busy` gives.
//!
//! # What has run where
//!
//! On `wasm32-unknown-unknown` under the gate's Node shim, whose
//! `transactionSync` is `transaction_model` over `SAVEPOINT`, and under
//! `workerd`, local and deployed: `harness/workerd` runs the ingest family
//! through `namespaced_from_object_state` over a real object (#108 part E3),
//! and the write-group family on the same fixtures (#420).
//! The primitive itself is probed there by `/transaction-probe` routes. The
//! 1,024-event ceiling is the declared policy; below it, local `workerd`
//! commits every call at 1,024 events of 1 or of 1,024 tags (about two
//! statements and the tags per foreign row, in one transaction), measured in
//! `experiments/durable-object-limits/results/run-workerd-local-2026-10-31-ingest.txt`.
//!
//! # Why here, and why behind `sync`
//!
//! **Here**, as a child of `event_store`, because a module's private items are
//! visible to its descendants: this reaches the writer, the identity read, the
//! decoders and the ceilings without any of them being widened. **`sync`**
//! because the port is an optional dependency: a consumer who never replicates
//! compiles none of this. It was `cfg(test)` until part E published
//! `happenstance-sync`.

use core::num::NonZeroUsize;
use core::slice;

use futures_core::Stream;
use happenstance_core::{
    AppendCondition, AppendError, Event, EventId, EventStore, Query, ReadOptions, RecordedAt,
    SequencePosition, SequencedEvent, StoreId,
};
use happenstance_sync::{
    Classify, FailureClass, GroupPage, IngestError, IngestGroup, IngestStore, Ingested,
    ReplicatedEvent, Watermark, WriteGroupStore,
};

use super::removal::{Probe, answer};
use super::{
    CloudflareEventStore, CloudflareEventStoreError, MAX_SAFE_POSITION, decode_position,
    insert_statement, max_position, now, position_as_i64,
};
use worker::wasm_bindgen::JsValue;
use worker::worker_sys::DurableObjectState;

use crate::js::{JsHandle, JsThrow};
use crate::namespace::{TableNamespace, Tables};
use crate::sql_storage::{SqlError, SqlStorage, SqlValue, storage_from_durable_object_state};
use transaction::{Settled, Transactions};

/// The ingest-only stamp.
///
/// `OR IGNORE` is the dedupe: `UNIQUE (origin_store, origin_position)` refuses
/// a held identity and SQLite skips the row, so `RETURNING` yields a row only
/// for a stamp that landed (`harness/workerd`'s `update-or-ignore-returning`
/// probe measures it on the runtime). The `IS NULL` guard makes it
/// impossible to restamp an event.
///
/// The same statement names the row's write group and, on the group's first
/// landed row, stores the guard the group arrived under (#420), so a landed
/// row is never written twice: a Durable Object bills every row an `UPDATE`
/// writes. A stamp that does not land writes neither.
fn stamp_foreign_sql(tables: &Tables) -> String {
    format!(
        "UPDATE OR IGNORE {} SET origin_store = ?, origin_position = ?, \
         write_group = ?, group_guard = ? \
         WHERE position = ? AND origin_position IS NULL RETURNING position",
        tables.event
    )
}

/// Whether the staged row at `?` is the event held under the origin pair
/// `(?, ?)`, content and recorded time both (SY-42).
///
/// Asked only after the stamp met that pair, so it decides no skip: an identity
/// can name two events when a store goes back past events it has synced, and
/// this says whether it did. Row against row, so nothing is bound again and both
/// sides were encoded by the one `INSERT`. `IS` for the metadata, the one
/// nullable column. Two seeks: the primary key and the origin index.
fn holds_the_same_sql(tables: &Tables) -> String {
    format!(
        "SELECT EXISTS (SELECT 1 FROM {event} AS staged, {event} AS held \
         WHERE staged.position = ? AND held.origin_store = ? AND held.origin_position = ? \
         AND staged.event_type = held.event_type AND staged.data = held.data \
         AND staged.metadata IS held.metadata AND staged.tags = held.tags \
         AND staged.recorded_at = held.recorded_at)",
        event = tables.event
    )
}

/// Removes the staged row of a skipped event.
///
/// Guarded on `IS NULL`, so it can only ever delete a row that is not an
/// event. It has no tag rows: tags are written only after a stamp lands.
fn discard_staged_sql(tables: &Tables) -> String {
    format!(
        "DELETE FROM {} WHERE position = ? AND origin_position IS NULL",
        tables.event
    )
}

/// The highest origin position held per origin store, in two seeks an origin:
/// from each to the next, and to its last row. A `GROUP BY` asks the same and
/// bills for every event (#666). A staged row holds no origin, so none is seen.
fn watermark_sql(Tables { event, .. }: &Tables) -> String {
    format!(
        "WITH RECURSIVE origin(store) AS (SELECT min(origin_store) FROM {event} UNION ALL \
         SELECT (SELECT min(e.origin_store) FROM {event} AS e WHERE e.origin_store > origin.store) \
         FROM origin WHERE origin.store IS NOT NULL) \
         SELECT store AS origin_store, (SELECT max(e.origin_position) FROM {event} AS e \
         WHERE e.origin_store = origin.store) AS position FROM origin WHERE store IS NOT NULL"
    )
}

/// A Durable Object event store that can also ingest: the store, and the
/// object's storage, whose `transactionSync` makes one call one transaction.
///
/// It implements [`EventStore`] by delegating to the store it wraps, and
/// [`IngestStore`], `happenstance-sync`'s port, in the bare flavour only, as the
/// store does. Built only from the object's [`DurableObjectState`], because
/// that is where `transactionSync` lives; there is no ingest store that cannot
/// transact. The schema is the store's: run
/// [`CloudflareEventStore::migrate`] over the same object before the first
/// ingest, as before the first append.
///
/// `Clone` aliases the same object, as the store's own does.
///
/// # Examples
///
/// A `#[durable_object]` class receives a [`worker::State`], and
/// [`State::as_raw`](worker::State::as_raw) lends the raw state it wraps.
///
/// ```no_run
/// use happenstance_cloudflare::worker::State;
/// use happenstance_cloudflare::{CloudflareEventStore, CloudflareIngestStore, SqlStorage};
///
/// # fn build(state: &State) -> Result<CloudflareIngestStore, Box<dyn std::error::Error>> {
/// CloudflareEventStore::new(SqlStorage::from_state(state)).migrate()?;
/// let store = CloudflareIngestStore::from_object_state(state.as_raw())?;
/// # Ok(store)
/// # }
/// ```
#[derive(Debug, Clone)]
#[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
pub struct CloudflareIngestStore {
    /// The store this ingests into. Owned, because the wrapper keeps it.
    store: CloudflareEventStore,
    /// The object's synchronous transaction.
    transactions: Transactions,
}

impl CloudflareIngestStore {
    /// An ingest store over the object `state` belongs to, keeping its log in
    /// the unprefixed tables [`CloudflareEventStore::new`] uses.
    ///
    /// Borrows `state`: it keeps a handle onto the object's storage, and binds
    /// its SQL storage as [`SqlStorage::from_state`] does.
    ///
    /// # Errors
    ///
    /// [`CloudflareEventStoreError::Sql`] if reading `state.storage` or
    /// `storage.transactionSync` throws, or if `transactionSync` is absent or
    /// not a function.
    ///
    /// # Panics
    ///
    /// A known limitation (#108): a `storage` getter that succeeds once and then
    /// throws reaches an `unwrap` inside `worker` 0.10's `State::storage`, which
    /// has no fallible public path.
    pub fn from_object_state(
        state: &DurableObjectState,
    ) -> Result<Self, CloudflareEventStoreError> {
        Self::over_object_state(state, CloudflareEventStore::new)
    }

    /// [`from_object_state`](Self::from_object_state), keeping this log in
    /// `namespace`'s own tables, as [`CloudflareEventStore::namespaced`] does.
    ///
    /// # Errors
    ///
    /// [`from_object_state`](Self::from_object_state)'s.
    ///
    /// # Panics
    ///
    /// [`from_object_state`](Self::from_object_state)'s.
    pub fn namespaced_from_object_state(
        state: &DurableObjectState,
        namespace: &TableNamespace,
    ) -> Result<Self, CloudflareEventStoreError> {
        Self::over_object_state(state, |sql| {
            CloudflareEventStore::namespaced(sql, namespace)
        })
    }

    /// The one path both public constructors take: the storage object first,
    /// read through the throwing getter so a throw is an error, and only then
    /// the SQL binding over it. That binding reads the same getter again
    /// through `worker::State::storage`, which unwraps; it is reached only
    /// after the first read has answered.
    fn over_object_state(
        state: &DurableObjectState,
        store: impl FnOnce(SqlStorage) -> CloudflareEventStore,
    ) -> Result<Self, CloudflareEventStoreError> {
        let storage = state
            .storage()
            .map_err(|thrown| SqlError::Thrown(JsThrow::new(&JsHandle::new(thrown))))?;
        // `worker::State::from` consumes, so it gets a clone of the value: a
        // second reference to the same JavaScript object, not a copy (H-08).
        // The path `SqlStorage::from_state` takes, so both bind one object.
        let sql = storage_from_durable_object_state(AsRef::<JsValue>::as_ref(state).clone());
        Self::open(store(sql), JsHandle::new(storage.into()))
    }

    /// An ingest store over `store`, transacting through `storage`'s
    /// `transactionSync`.
    ///
    /// # Errors
    ///
    /// [`Transactions::of`]'s: `storage` offers no `transactionSync`.
    fn open(
        store: CloudflareEventStore,
        storage: JsHandle,
    ) -> Result<Self, CloudflareEventStoreError> {
        Ok(Self {
            store,
            transactions: Transactions::of(storage)?,
        })
    }

    /// The ceilings, the origin checks, then one transaction, so every refusal
    /// but a failed write comes before the first statement.
    ///
    /// Synchronous, so it awaits nothing.
    fn ingest_groups(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<CloudflareEventStoreError>> {
        // An empty pull writes nothing, and compensation needs a landed event
        // (SY-11), so there is nothing to transact.
        if groups.iter().all(|group| group.events.is_empty()) {
            return Ok(Ingested::default());
        }

        // Against the worst case, the whole call: every foreign event and every
        // compensation, whichever of them turn out to be skips. Both totals,
        // the events and their tags, count compensation alike.
        let len = groups.iter().fold(0_usize, |len, group| {
            len.saturating_add(group.events.len())
                .saturating_add(group.compensation.len())
        });
        let events = groups.iter().flat_map(|group| {
            group
                .events
                .iter()
                .map(|replicated| &replicated.event)
                .chain(group.compensation)
        });
        if let Some((limit, len)) = self.store.ceilings.exceeded(len, events) {
            return Err(IngestError::exceeds_store_limit(limit, len));
        }

        let plan = groups
            .iter()
            .map(GroupPlan::try_from)
            .collect::<Result<Vec<_>, _>>()
            .map_err(IngestError::Store)?;
        // One stamp per call for the compensation, as `append` stamps one per
        // batch.
        let recorded_at = now();

        match self
            .transactions
            .run(|| self.write_call(&plan, recorded_at))
        {
            Settled::Committed(ingested) => Ok(ingested),
            Settled::RolledBack(Refusal::Unheld(id)) => Err(IngestError::unheld_own_identity(id)),
            Settled::RolledBack(Refusal::Failed(error)) | Settled::Primitive(error) => {
                Err(IngestError::Store(error))
            }
        }
    }

    /// Writes the planned call. Runs inside the transaction, and an `Err` rolls
    /// the whole call back.
    fn write_call(
        &self,
        plan: &[GroupPlan<'_>],
        recorded_at: RecordedAt,
    ) -> Result<Ingested, Refusal> {
        // Read inside the transaction, so the claim check and the compensation
        // stamp use the identity current when the call runs.
        let own = self.store.incarnation()?;
        // The head, read as the call's first read, and only when the call
        // carries a claim. A claim is judged only against `ClaimCheck::Against`,
        // so none is ever judged without it; its `None` is an empty store,
        // which holds no own identity.
        let claims = if plan.iter().any(|group| group.claims(own)) {
            ClaimCheck::Against(max_position(&self.store.sql, &self.store.tables)?)
        } else {
            ClaimCheck::NoClaim
        };

        // The removal record (SY-40), asked once whether it holds anything,
        // inside the transaction, where no removal can land before the writes
        // it decides.
        let removed = Probe::open(&self.store.sql, &self.store.tables)?;

        let call = Call {
            own,
            claims,
            removed,
            insert: insert_statement(&self.store.tables),
            recorded_at,
        };
        let mut ingested = Ingested::default();
        for group in plan {
            self.write_group(&call, group, &mut ingested)?;
        }
        Ok(ingested)
    }

    /// Writes one group of the call: each foreign event, then, if any landed,
    /// its compensation, all as one write group (#420).
    ///
    /// The group is named by the first of its rows that lands, which is not
    /// known until a stamp lands: a re-delivered head is skipped and its staged
    /// row discarded (I-2). Until then each candidate names itself and carries
    /// the guard, so whichever lands first holds both, and every row after it
    /// names it. The compensation joins it through append's writer.
    fn write_group(
        &self,
        call: &Call<'_>,
        group: &GroupPlan<'_>,
        ingested: &mut Ingested,
    ) -> Result<(), Refusal> {
        let mut first: Option<SequencePosition> = None;
        // Encoded once, at the first candidate, and only if there is a guard.
        let mut stored_guard: Option<Vec<u8>> = None;
        for (event, origin) in &group.events {
            // Recorded as removed (SY-40): held, so skipped before append's
            // `INSERT` stages it. It spends no position, cannot be refused
            // under SY-38 and cannot name the group or carry its guard. One
            // the record does not hold goes through the stamp's `UNIQUE` as
            // before, so a held event still dedupes there (VT-8).
            if call.removed.recorded(origin.store, origin.position)? {
                ingested.skipped = ingested.skipped.saturating_add(1);
                continue;
            }
            let position = self
                .store
                .insert_row(&call.insert, &event.event, event.recorded_at)?;
            let (names, guard) = if let Some(first) = first {
                (first, None)
            } else {
                if stored_guard.is_none() {
                    stored_guard = store_guard(group.guard, position)?;
                }
                (position, stored_guard.as_deref())
            };
            if self.stamp_foreign(position, *origin, names, guard)? {
                self.store
                    .write_tag_rows(slice::from_ref(&event.event), &[position])?;
                ingested.appended = ingested.appended.saturating_add(1);
                first.get_or_insert(position);
                // It landed, so this store did not hold it.
                if origin.store == call.own {
                    return Err(Refusal::Unheld(event.id));
                }
            } else {
                if !self.holds_the_same(position, *origin)? {
                    ingested.diverged.insert(event.id);
                }
                self.discard_staged(position)?;
                ingested.skipped = ingested.skipped.saturating_add(1);
                // Skipped above the head: the row it met is this call's own
                // compensation, so this store did not hold it either. Every
                // own-identity row has `origin_position = position`, and an
                // unheld claim never lands, so at or below the head it is a
                // held echo.
                if let ClaimCheck::Against(head) = call.claims
                    && origin.store == call.own
                    && head.is_none_or(|head| origin.position > position_as_i64(head))
                {
                    return Err(Refusal::Unheld(event.id));
                }
            }
        }
        if let Some(first) = first
            && !group.compensation.is_empty()
        {
            // Append's writer, which stamps `(own, position)` through its own
            // `IS NULL` marker, and names `first` as the rows' write group. A
            // collision there would mean an own identity already sits at a
            // fresh position, which this adapter cannot produce, so it raises
            // rather than skips.
            let mut positions = Vec::with_capacity(group.compensation.len());
            self.store.write_rows(
                call.own,
                group.compensation,
                call.recorded_at,
                Some(first),
                &mut positions,
            )?;
            ingested.compensated = ingested
                .compensated
                .saturating_add(group.compensation.len());
        }
        Ok(())
    }

    /// Stamps the staged row at `position` with `origin`, names `group` as its
    /// write group and stores `guard` on it, and says whether the stamp landed.
    fn stamp_foreign(
        &self,
        position: SequencePosition,
        origin: StoredOrigin,
        group: SequencePosition,
        guard: Option<&[u8]>,
    ) -> Result<bool, CloudflareEventStoreError> {
        let mut cursor = self.store.sql.exec(
            &stamp_foreign_sql(&self.store.tables),
            &[
                SqlValue::Blob(origin.store.to_bytes().to_vec()),
                SqlValue::Integer(origin.position),
                SqlValue::Integer(position_as_i64(group)),
                // `worker`'s binding owns what it binds, as `insert_row`'s do.
                guard.map_or(SqlValue::Null, |guard| SqlValue::Blob(guard.to_vec())),
                SqlValue::Integer(position_as_i64(position)),
            ],
        )?;
        Ok(cursor.next_row().transpose()?.is_some())
    }

    /// Whether the staged row at `position` has the content and recorded time of
    /// the event held under `origin`, as [`holds_the_same_sql`] asks it.
    fn holds_the_same(
        &self,
        position: SequencePosition,
        origin: StoredOrigin,
    ) -> Result<bool, CloudflareEventStoreError> {
        answer(
            &self.store.sql,
            &holds_the_same_sql(&self.store.tables),
            &[
                SqlValue::Integer(position_as_i64(position)),
                SqlValue::Blob(origin.store.to_bytes().to_vec()),
                SqlValue::Integer(origin.position),
            ],
            "the comparison with the held event",
        )
    }

    /// Deletes the staged row at `position`, which a skipped event left.
    fn discard_staged(&self, position: SequencePosition) -> Result<(), CloudflareEventStoreError> {
        self.store.sql.exec(
            &discard_staged_sql(&self.store.tables),
            &[SqlValue::Integer(position_as_i64(position))],
        )?;
        Ok(())
    }

    /// The highest origin position held from each origin store. A few seeks an
    /// origin in the origin index, nothing cached.
    fn origin_watermark(&self) -> Result<Watermark, CloudflareEventStoreError> {
        let mut cursor = self
            .store
            .sql
            .exec(&watermark_sql(&self.store.tables), &[])?;
        let mut watermark = Watermark::new();
        while let Some(row) = cursor.next_row().transpose()? {
            match row.values() {
                [SqlValue::Blob(store), position] => {
                    let store = <[u8; 16]>::try_from(store.as_slice()).map_err(|_| {
                        CloudflareEventStoreError::ColumnType {
                            column: "event.origin_store",
                        }
                    })?;
                    watermark.advance(
                        StoreId::from_bytes(store),
                        decode_position(position, "event.origin_position")?,
                    );
                }
                [_, _] => {
                    return Err(CloudflareEventStoreError::ColumnType {
                        column: "event.origin_store",
                    });
                }
                values => {
                    return Err(CloudflareEventStoreError::RowShape {
                        expected: 2,
                        actual: values.len(),
                    });
                }
            }
        }
        Ok(watermark)
    }
}

// The bare flavours, the only ones a Durable Object store has, and only those
// names in scope here (constraint 4).
impl EventStore for CloudflareIngestStore {
    type Error = CloudflareEventStoreError;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> {
        self.store.read(query, options)
    }

    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        self.store.append(events, condition).await
    }

    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        self.store.head().await
    }

    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        self.store.contains_event_id(id).await
    }
}

/// `Busy` is never produced: a Durable Object has no other writer (the module
/// documentation). A dropped `ingest` future has already committed or rolled
/// back, because the body awaits nothing.
impl IngestStore for CloudflareIngestStore {
    // The bare adapter error, as the other runs: the port's `IngestError`
    // carries capacity and the unheld identity in arms of its own.
    type Error = CloudflareEventStoreError;

    /// The `store_meta` row, read on every call.
    async fn store_id(&self) -> Result<StoreId, Self::Error> {
        self.store.store_id()
    }

    async fn ingest(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<Self::Error>> {
        self.ingest_groups(groups)
    }

    async fn watermark(&self) -> Result<Watermark, Self::Error> {
        self.origin_watermark()
    }
}

/// The log in the writes that made it (SY-39), from the two columns `migrate`
/// adds: what a runner pushes from and a `StoreSyncPeer` serves a pull from.
/// On this wrapper rather than on [`CloudflareEventStore`] because both of
/// those bind it beside [`IngestStore`]. The bare flavour, as the others here.
/// Synchronous inside, so a dropped future has already read or failed.
impl WriteGroupStore for CloudflareIngestStore {
    type Error = CloudflareEventStoreError;

    async fn read_groups(
        &self,
        after: Option<SequencePosition>,
        max_events: NonZeroUsize,
    ) -> Result<GroupPage, Self::Error> {
        self.store.read_write_groups(after, max_events)
    }
}

/// An ingested event's origin, in the shape this runtime binds exactly: parse,
/// don't validate (API-03).
///
/// `worker` binds an integer as `i as f64` (`worker-0.10.0/src/sql.rs:112-123`),
/// so an origin position or a recorded time past 2^53 − 1 would be stored as a
/// neighbour of itself. Building one of these is the check, so no statement is
/// ever issued for a value that cannot land exactly.
#[derive(Debug, Clone, Copy)]
struct StoredOrigin {
    /// The store that minted the event.
    store: StoreId,
    /// The position its origin gave it, as the integer column holds it.
    position: i64,
}

impl TryFrom<&ReplicatedEvent> for StoredOrigin {
    type Error = CloudflareEventStoreError;

    /// Borrows, because it reads two `Copy` fields and the recorded time.
    fn try_from(event: &ReplicatedEvent) -> Result<Self, Self::Error> {
        let origin = event.id.position();
        let position = i64::try_from(origin.get())
            .ok()
            .filter(|position| *position <= MAX_SAFE_POSITION)
            .ok_or(CloudflareEventStoreError::OriginPositionOutOfRange { position: origin })?;
        let millis = event.recorded_at.as_millis();
        if !(-MAX_SAFE_POSITION..=MAX_SAFE_POSITION).contains(&millis) {
            return Err(CloudflareEventStoreError::RecordedAtOutOfRange {
                recorded_at: event.recorded_at,
            });
        }
        Ok(Self {
            store: event.id.store(),
            position,
        })
    }
}

/// One group, checked, borrowing the caller's batch: no payload is cloned
/// (H-08).
struct GroupPlan<'a> {
    /// Each foreign event beside its checked origin, in batch order.
    events: Vec<(&'a ReplicatedEvent, StoredOrigin)>,
    /// The group's compensation.
    compensation: &'a [Event],
    /// The condition the group arrived under, stored on its first landed row.
    guard: Option<&'a AppendCondition>,
}

impl GroupPlan<'_> {
    /// Whether any foreign event of this group claims `own`.
    fn claims(&self, own: StoreId) -> bool {
        self.events.iter().any(|(_, origin)| origin.store == own)
    }
}

impl<'a> TryFrom<&IngestGroup<'a>> for GroupPlan<'a> {
    type Error = CloudflareEventStoreError;

    /// The first origin this runtime cannot bind, in batch order, refuses it.
    fn try_from(group: &IngestGroup<'a>) -> Result<Self, Self::Error> {
        let events = group
            .events
            .iter()
            .map(|event| StoredOrigin::try_from(event).map(|origin| (event, origin)))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            events,
            compensation: group.compensation,
            // Only a position-free guard is kept: one carrying `after` is
            // refused, not kept (SY-6, ADR-0114 (i)).
            guard: group.kept_guard(),
        })
    }
}

/// What every group of one call is written against.
struct Call<'s> {
    /// This store's identity, read inside the transaction.
    own: StoreId,
    /// Whether, and against what, a claim of `own` is judged.
    claims: ClaimCheck,
    /// The removal record, borrowing the store's storage for the call.
    removed: Probe<'s>,
    /// Append's `INSERT`, rendered once per call.
    insert: String,
    /// The compensation's one recorded time.
    recorded_at: RecordedAt,
}

/// What a call knows of the head when it judges a claim of its own identity.
#[derive(Debug, Clone, Copy)]
enum ClaimCheck {
    /// The call carries no claim, so the head was not read.
    NoClaim,
    /// The head, read as the call's first read; `None` is an empty store,
    /// which holds no own identity.
    Against(Option<SequencePosition>),
}

/// `guard` in `happenstance-sync`'s stored form, for the group whose first
/// landed row would be `first`.
///
/// # Errors
///
/// [`StoredGuard`](CloudflareEventStoreError::StoredGuard) if the codec
/// refuses it, which rolls the call back.
fn store_guard(
    guard: Option<&AppendCondition>,
    first: SequencePosition,
) -> Result<Option<Vec<u8>>, CloudflareEventStoreError> {
    guard
        .map(happenstance_sync::write_group::encode_guard)
        .transpose()
        .map_err(|source| CloudflareEventStoreError::StoredGuard { first, source })
}

/// Why a call rolled back.
enum Refusal {
    /// A foreign event claims this store's own identity at a position it did
    /// not hold (SY-38).
    Unheld(EventId),
    /// A statement failed.
    Failed(CloudflareEventStoreError),
}

/// So `?` reads cleanly in `write_call`.
impl From<CloudflareEventStoreError> for Refusal {
    fn from(error: CloudflareEventStoreError) -> Self {
        Self::Failed(error)
    }
}

/// SY-36's class for each way this adapter fails.
///
/// Exhaustive over this crate's own enums, with no wildcard, so a new variant
/// does not compile until somebody decides its class. `SqlError` is
/// `#[non_exhaustive]`, but it is this crate's, so an in-crate match needs no
/// wildcard either. Coherence allows the impl: a foreign trait on a local type.
#[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
impl Classify for CloudflareEventStoreError {
    fn class(&self) -> FailureClass {
        match self {
            Self::Sql(sql) => match sql {
                // A re-entrant statement was in flight, or a cursor outlived the
                // statement after it: the next attempt finds the storage free
                // and takes a fresh cursor.
                SqlError::AlreadyBorrowed | SqlError::CursorInvalidated => FailureClass::Transient,
                // An object's storage cap does not empty itself, and a thrown
                // storage error fails the same way again: under workerd a
                // trigger's RAISE and a missing table each recurred on the
                // identical retry (#108 part E3's census, in
                // experiments/durable-object-limits). No message is parsed; a
                // full object could not be staged there (the PRAGMA is refused).
                SqlError::StorageLimitExceeded | SqlError::Thrown(_) => FailureClass::Stop,
            },
            // Past what a binding carries exactly, so it can never land here,
            // and the rest of the batch can: VT-25's "park it".
            Self::OriginPositionOutOfRange { .. } | Self::RecordedAtOutOfRange { .. } => {
                FailureClass::Park
            }
            // Append's: its rows are not events (ES-18), so the failure that
            // stopped it is the one that matters.
            Self::PartialBatch { cause, .. } => cause.class(),
            // A corrupt store or a missing schema, which fails the same way
            // again.
            Self::RowShape { .. }
            | Self::ColumnType { .. }
            | Self::StoredEventType(_)
            | Self::StoredTag(_)
            | Self::CorruptTags
            | Self::UnstampedEvent { .. }
            | Self::StoredPosition { .. }
            // The write-group read (#420): a guard column no build of the
            // codec wrote, or groups stored out of order. Both are what the
            // object holds, so the same read fails the same way again.
            | Self::StoredGuard { .. }
            | Self::GroupOrder(_) => FailureClass::Stop,
        }
    }
}

// Below the `Classify` impl, so that no line the decision records cite above
// it moves.
#[cfg(all(test, target_arch = "wasm32"))]
impl CloudflareIngestStore {
    /// The same store, refusing calls against `ceilings`: the event store's
    /// seam, one wrapper up.
    #[must_use]
    pub(crate) fn with_ceilings(mut self, ceilings: super::Ceilings) -> Self {
        self.store = self.store.with_ceilings(ceilings);
        self
    }
}

mod transaction;

// The Node shim's `transactionSync`, which the tests below install.
#[cfg(all(test, target_arch = "wasm32"))]
use super::transaction_model as model;

#[cfg(test)]
mod tests;
