//! Postgres-backed [`SendEventStore`].
//!
//! # Status
//!
//! Implemented, and run rather than asserted: **107 of 107** gated tests pass
//! against a live PostgreSQL 17.10 — the 95 rules of `event_store_conformance!`,
//! the 5 of `event_store_concurrency_conformance!` at `CONTENDERS = 64`, the
//! model family, and this crate's own six.
//!
//! One of those 105 **runs weaker than the rest**, and it is named here: the
//! fixture declines `READ_YOUR_OWN_WRITES`, so `ops_agree_with_the_model` runs
//! its trailing model, whose rustdoc lists what it gives up. A condition here
//! judges every committed row and a read shows only rows below the frontier,
//! deliberately different sets — see *What this store costs a caller* on the
//! crate root — and the trailing model predicts over the first. The counts
//! above read 101 and 89 until the `0.2.0` pass. The family was 93 rules and
//! had been since before this crate cleared it, so both numbers were
//! arithmetic on a stale one; it is 95 now, because ES-27 gained the two rules
//! that check a condition item's tags are AND-ed rather than keyed on the first.
//!
//! The concurrency family is the one that matters most: it is the first time an
//! adapter in this portfolio has cleared it against a store whose writers are
//! **not** serialised, which is the whole reason this crate is in the tree.
//!
//! The projection store beside this one is implemented too, and the crate carries
//! no `#![allow(clippy::todo)]` any more — it left with the last stub, which is
//! the contract it was written under.
//!
//! # Cancellation
//!
//! **A dropped `append` future cannot be cancelled by this adapter, and the
//! batch may already have committed.** ES-23 is `[FROZEN]` and obliges every
//! adapter to say which of its two outcomes it has; this is ours, and it is the
//! less comfortable one.
//!
//! The mechanism is `on_runtime`, which is `Handle::spawn(work).await`. Dropping
//! the caller's future drops only the `JoinHandle`. Tokio **detaches** a spawned
//! task rather than cancelling it, so the transaction underneath carries on: the
//! `INSERT` runs, the `COMMIT` runs, and there is nobody left to tell. Nothing
//! in this adapter observes the drop, so nothing can react to it.
//!
//! A caller **MUST NOT** read a dropped `append` future as evidence either way —
//! not that it committed, and not that it did not. The resolution is ES-24's:
//! reissue the identical batch. Event identity makes the reissue idempotent, so
//! the second attempt either lands (the first did not commit) or is refused as a
//! duplicate (it did), and both answers are true ones.
//!
//! This is precisely the shape ES-23's own `Rejects:` names, reached through
//! `spawn` rather than `spawn_blocking`. It is **not** `happenstance-sqlite`'s
//! answer and must not be described in its words: that adapter says there is
//! nothing to drop, because its `append` has no suspension point at all. Ours
//! has one, and what is on the other side of it keeps running.
//!
//! # The schema
//!
//! Authoritative in `migrations/0001_event_log.sql`, compiled in by
//! [`crate::migration::MIGRATION_1`] and applied by [`crate::migration::apply`].
//! It is not restated here: the SQLite adapter keeps its schema as a Rust
//! constant mirrored into a doc comment and needs a test comparing the two
//! against `sqlite_master`, because the copies drift. A file has no second copy
//! to drift from.
//!
//! What is worth reading before the file: `position` carries **no column
//! default** and is not `bigserial`; the sequence is read explicitly, by the one
//! function that draws; and rows go in through the functions
//! `migrations/0005_schema_version.sql` creates, which keep the order every read
//! and `head` rely on.
//!
//! `position` is deliberately **not** `bigserial`. That is the whole subject of
//! this module's ES-10 note below: a `serial` column is `nextval()`, and
//! `nextval()` is where the invariant is lost.
//!
//! # ES-10, and what this adapter pays for it
//!
//! ES-10 says position order is visibility order: once a reader has seen
//! position *P*, nothing at or below *P* may appear later. A naive Postgres
//! adapter breaks it, because `nextval()` allocates outside the transaction — a
//! writer takes 99, a writer that started later takes 100 and commits first, and
//! a reader who conditioned on `after: Some(100)` never sees the 99 that would
//! have violated its boundary. There is no error, no rejected append and no
//! failing test; there is a read model that is correct about a state the
//! business forbids.
//!
//! **This adapter buys the invariant on the read side, from transaction ids, and
//! the choice was measured rather than preferred.** ADR-0024 is the record, and
//! ADR-0121 the one that corrected it. Every writer takes its transaction id,
//! draws its positions, and then writes its rows in a subtransaction, so each
//! row's `xmin` is newer than any draw below it. A read and `head` admit the
//! rows up to the highest one whose `xmin` is below
//! `pg_snapshot_xmin(pg_current_snapshot())`, the id beneath which nothing is
//! still running. Migration 5 has the argument in full. The mechanism does not
//! deny that `nextval()` allocates outside the transaction — it stops treating
//! position order as *visibility* order and moves the guard to the read side.
//!
//! Until `0.9.0` a row was admitted by its own transaction id alone, and that
//! was not enough. A writer that took its id late could hold a low position
//! while a higher row was already admitted, and a reader that had moved past the
//! gap never came back for it (#570).
//!
//! What that asks of this adapter's types and its append path:
//!
//! * **Writers do not wait for each other**, which is the property this crate
//!   exists to have, and [`SendEventStore::append`]'s signature is untouched.
//!   What an append condition costs is a lock per event type and per tag: shared
//!   for a writer, exclusive for a guard. So a conditional append waits for the
//!   writers its condition could see, and they for it, and nobody else does,
//!   except beside a batch too wide for a lock per name (the crate root says
//!   how wide).
//!   It ran `SERIALIZABLE` until `0.9.0`, which a writer at any lower level is
//!   invisible to (#571).
//! * **The cost is read-side, and it is structural rather than incremental.**
//!   Every read gains the visibility predicate, evaluated once, by the first
//!   page's statement, whose answer bounds every later page. Not per page: the
//!   frontier advances between pages, and a read that asked again would grow
//!   while its caller read it, which ES-11 forbids. No transaction holds the
//!   pages together (#601), because once this frontier has been seen nothing
//!   can appear beneath it.
//! * **`head` reports the frontier rather than the maximum position**, so
//!   freshly committed events are invisible until the frontier passes them. That
//!   is a **capability** limit rather than a type error: the adapter compiles,
//!   and then read-your-own-writes does not hold.
//!
//! **The two numbers.** Steady state, measured against this built adapter with
//! the predicate removed as the paired baseline: the median ratio straddles 1.0
//! at every concurrency level with about a 20% spread, so no cost large enough
//! to matter is measurable — and the arms that cost 16x and 30x would be
//! unmissable at that precision. Staleness, which is the real bill: a median of
//! 0.593 ms unloaded and **4,799 ms behind a five-second write transaction held
//! anywhere on the cluster**, against an unguarded arm unaffected by the same
//! hold at 0.595 ms.
//!
//! **The alternative that lost, named once so it is not re-proposed.** A
//! tag-keyed advisory lock is the cheapest rival — 0.935 of baseline at 64
//! writers, nearly free — and it lost on the **invariant** rather than on cost:
//! it buys a per-boundary property where ES-10 states a global one, which makes
//! `AppendCondition` sound and the projection checkpoint unsound. Ranking the
//! arms by throughput would have selected it. It is what append conditions use
//! now, for the property it does buy. The two that serialise every
//! writer, a sequence table and a constant advisory lock, are correct and lost
//! on cost at 0.062 and 0.033.
//!
//! What follows for a caller, and the crate does not soften it: `head` is a
//! frontier, read-your-own-writes does not hold and is not claimed, and the
//! staleness bound is the longest open write transaction on the cluster — which
//! a consumer neither controls nor can necessarily observe. The crate root
//! states that bill where a consumer meets it first.
//!
//! `references/adr/0024-position-visibility-mechanism.md` carries the argument,
//! the losing arms and what each lost on, and the parts this decision inherits
//! rather than owns.

use futures_core::Stream;
use happenstance_core::{
    AppendCondition, AppendError, ConditionViolated, Event, EventId, Query, ReadOptions,
    RecordedAt, SendEventStore, SequencePosition, SequencedEvent, StoreId, StoreLimit,
};
use sqlx::PgPool;
use std::future::Future;
use tokio::runtime::Handle;

use crate::error::PostgresEventStoreError;
use crate::read_stream::PgReadStream;

/// A Postgres-backed event store.
///
/// Holds a [`PgPool`] rather than a connection, which is the shape difference
/// that makes this crate an instrument: readers and writers do not queue behind
/// one another, so nothing about the storage layer supplies ES-10 for free.
///
/// # What this store does not promise
///
/// It buys ES-10 on the read side, from transaction ids, so
/// [`head`](SendEventStore::head) reports a **visibility frontier** rather than
/// the highest position assigned, and **read-your-own-writes does not hold**.
/// Staleness is bounded by the longest open write transaction anywhere on the
/// cluster. Those are capability limits rather than defects; the crate root
/// states them in full, and [`append`](SendEventStore::append) and
/// [`head`](SendEventStore::head) each state the half a caller meets there.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct PostgresEventStore {
    pool: PgPool,
    // There is deliberately no identity field. A cached copy cannot be reset
    // through `&self`, so a handle open across a re-mint would go on stamping
    // the retired identity onto positions a restore hands out again, the pair
    // VT-6 forbids. Every append reads the row inside its own transaction
    // (ADR-0086 §7.1), so the persisted row is the only copy and there is
    // nothing stale to guard.
    /// The runtime an operation hops onto when its caller is executing on none.
    ///
    /// # Why a store needs this at all
    ///
    /// `sqlx` requires a tokio runtime in thread-local scope, and this store is
    /// called from threads that have none. That is not hypothetical: the
    /// conformance suite's concurrency family runs each contender on a raw OS
    /// thread driving `block_on`, deliberately -- the testkit has no runtime
    /// dependency and must not acquire one, because CF-20 and CF-23 exist so the
    /// suite runs on `wasm32` and under a caller-supplied harness. Without a
    /// bridge, every rule in that family panics inside `sqlx`'s `missing_rt`,
    /// which is exactly what the first run of it did.
    ///
    /// Captured at construction as the **fallback**, because a store is built
    /// inside the harness's runtime and used outside it; the executing runtime
    /// is preferred (ADR-0081, reordering ADR-0022 §9; `tests/runtime_seam.rs`). The same
    /// shape `happenstance-sqlite` carries, for the same reason one layer down.
    ///
    /// # Why `spawn` and not `Handle::enter`
    ///
    /// `enter` is smaller and does not work. Its `EnterGuard` is `!Send`, so
    /// holding one across an `await` makes the future `!Send` and
    /// `SendEventStore` stops being implementable -- ADR-0001's constraint
    /// arriving from the other direction. Spawning moves the work onto the
    /// runtime that owns the reactor and leaves the caller's bare `block_on`
    /// waiting on a `JoinHandle`, which is a plain future and needs nothing.
    runtime: Option<Handle>,
    /// Whether reads carry the visibility frontier.
    ///
    /// Always `Visibility::Frontier` for a store any consumer can build.
    /// `Visibility::Naive` exists only under the `happenstance_naive_arm` rustc
    /// cfg, and only so that a conformance rule can be shown to REJECT the
    /// implementation this adapter deliberately is not. See
    /// `new_naive`, which exists under the same cfg.
    visibility: Visibility,
    /// Whether this handle has found the schema to be the one it writes (#579).
    schema: SchemaCheck,
}

/// Whether a store admits rows its transaction cannot yet vouch for.
///
/// Two arms of one adapter rather than two adapters, which is the point: the
/// naive arm differs from the shipped one in exactly the predicate under test
/// and in nothing else, so a rule that fails against it is failing on the
/// mechanism rather than on an unrelated difference between two codebases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Visibility {
    /// Reads and `head` stop at the frontier: the highest row whose `xmin` no
    /// running transaction is older than.
    Frontier,
    /// They do not. `head` is `max(position)` and a read admits every committed
    /// row, which is what `nextval()` allocating outside the transaction makes
    /// wrong.
    #[cfg(happenstance_naive_arm)]
    Naive,
}

impl Visibility {
    /// The query for the highest position this arm lets a caller see, as
    /// `position`: no row, or a null, on an empty log.
    ///
    /// It walks the primary key down from the top and stops at the first
    /// settled row, so it costs the rows in flight and not the log.
    ///
    /// `event_settled` is migration 5's, and its comment says why `xmin` is not
    /// simply compared: it is 32 bits and wraps.
    pub(crate) fn ceiling(self) -> &'static str {
        match self {
            Self::Frontier => {
                "SELECT position FROM event \
                 WHERE event_settled(xmin, pg_current_snapshot()) \
                 ORDER BY position DESC LIMIT 1"
            }
            #[cfg(happenstance_naive_arm)]
            Self::Naive => "SELECT max(position) AS position FROM event",
        }
    }

    /// [`ceiling`](Self::ceiling) as a `WHERE` fragment, already `AND`-able.
    ///
    /// The subquery names no column of the query around it, so the planner runs
    /// it once per statement.
    pub(crate) fn predicate(self) -> String {
        format!("position <= ({})", self.ceiling())
    }
}

impl PostgresEventStore {
    /// The largest `data` payload this store accepts, in **bytes of
    /// [`Event::data`]** — not of an encoded row, and not of `data` and
    /// `metadata` together.
    ///
    /// A **fact about this adapter**, not a trade. Postgres's own ceilings are
    /// far above it and are not the binding constraint: a `bytea` field tops out
    /// near 1 GB, and the wire protocol's `Bind` message near the same. Either
    /// number is unusable as a stated ceiling, because
    /// `append_reports_exceeded_store_limits` allocates the ceiling **plus one
    /// byte** and does it twice per run — a suite that pins a gigabyte per rule
    /// is a suite nobody runs.
    ///
    /// So this is an adapter policy, enforced in `append` before anything
    /// reaches the wire, and it is deliberately the same number
    /// `happenstance-sqlite` states: sixteen times VT-21's 65,536-byte floor.
    /// Two adapters agreeing on a policy number is worth more than two adapters
    /// each deriving a different one from a limit neither is anywhere near.
    pub const MAX_EVENT_DATA_LEN: usize = 1_048_576;

    /// The largest number of tags on one event this store accepts.
    ///
    /// Twice VT-22's floor of 64. Tags live in one `text[]` column rather than
    /// in a join table, so unlike the SQLite adapter a tag costs no extra row
    /// and no extra statement inside the write transaction — the cost here is
    /// the GIN index's, which builds one entry per element. Like the other two,
    /// a policy rather than a server limit; see
    /// [`MAX_EVENT_DATA_LEN`](Self::MAX_EVENT_DATA_LEN).
    pub const MAX_TAGS_PER_EVENT: usize = 128;

    /// The largest number of events this store accepts in one append.
    ///
    /// Twice VT-24's floor of 128, and the one of the three where a **real**
    /// Postgres limit is close enough to be worth writing down. The extended
    /// query protocol carries its parameter count in an `int16`, so one
    /// statement binds at most 65,535 parameters; at eight columns per event
    /// that is 8,191 events in a single multi-row `INSERT … VALUES`. `append`
    /// binds its columns as arrays instead, a fixed number of parameters
    /// whatever the batch size, and so has no such bound at all.
    ///
    /// The ceiling is far below either rather than derived from one: a number
    /// that encodes a SQL strategy is a decision taken by accident. It may be
    /// raised against evidence, and `append_reports_exceeded_store_limits` is
    /// what would find the current value wrong.
    pub const MAX_EVENTS_PER_BATCH: usize = 256;

    /// Wraps an existing pool.
    ///
    /// Takes a pool rather than a connection string because pool sizing,
    /// timeouts and TLS are the application's business, and because a store that
    /// builds its own pool cannot share one with the projection store beside it.
    ///
    /// # Runtimes
    ///
    /// Every operation runs on the tokio runtime it is **called** on. The runtime
    /// current here, at construction, is used only by a call made from a thread
    /// with no runtime at all (ADR-0081). Two obligations follow, and both are
    /// the application's, because it builds the pool and the runtimes:
    ///
    /// * **Call the store from a runtime with tokio's drivers enabled**:
    ///   `enable_all`, as `#[tokio::main]` and `#[tokio::test]` do. `sqlx`
    ///   acquires every connection under `tokio::time::timeout`, so a call from a
    ///   runtime built without `enable_time` fails as
    ///   [`Worker`](PostgresEventStoreError::Worker) carrying a panicked
    ///   `JoinError`, and opening a new connection needs `enable_io` as well.
    /// * **Open `pool` on a runtime that lives at least as long as the pool.** A
    ///   pooled connection's socket belongs to the I/O driver of the runtime that
    ///   opened it. Once that runtime is dropped, the pool usually notices and
    ///   opens another, but not always: a query can be handed the old connection
    ///   and fail as an [`Io`](sqlx::Error::Io) error. A pool
    ///   opens connections lazily, inside the call that needs one, so the
    ///   runtimes this store is called on should outlive the pool too. A pool in
    ///   a `static` initialised inside one `#[tokio::test]` and used by the next,
    ///   each on its own runtime, is the usual way to break this.
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            // `try_current` rather than `current`: `new` may legitimately be
            // called outside a runtime, and panicking there would make a library
            // out of a caller's ordering choice. The failure surfaces at the
            // first operation, as `NoRuntime`, if no runtime is found by then
            // either.
            runtime: Handle::try_current().ok(),
            visibility: Visibility::Frontier,
            schema: SchemaCheck::default(),
        }
    }

    /// A store with the visibility mechanism **removed**, for use as a negative
    /// control and for nothing else.
    ///
    /// # What this is for
    ///
    /// `nothing_below_an_observed_position_appears_later` (CF-13) is the rule
    /// this whole adapter exists to pass, and a rule no implementation can fail
    /// is decorative. This constructor builds the implementation it must fail:
    /// the same schema, the same append path, the same sequence — and `head` and
    /// `read` with the frontier predicate taken out, which is precisely the
    /// naive `nextval()` store the specification's ES-10 names in its
    /// `Rejects:`.
    ///
    /// Two arms of one adapter, not two adapters. Everything except the
    /// predicate under test is shared, so a rule that fails here is failing on
    /// the mechanism rather than on some unrelated difference.
    ///
    /// # Why it is behind a rustc cfg
    ///
    /// Not a Cargo feature, since `0.4.0`. A feature is something any manifest
    /// can switch on, and docs.rs builds with all of them, so the old
    /// `naive-arm` feature rendered a store that violates ES-10 on the published
    /// page. A cfg is set only by whoever runs the build —
    /// `RUSTFLAGS="-D warnings --cfg happenstance_naive_arm"`, the
    /// `tokio_unstable` idiom — so no consumer reaches it and no default build
    /// contains it. `tests/rule_controls.rs` and `tests/naive_arm_probe.rs`
    /// exercise it, and CI's live-postgres job builds and runs both.
    #[cfg(happenstance_naive_arm)]
    pub fn new_naive(pool: PgPool) -> Self {
        Self {
            visibility: Visibility::Naive,
            ..Self::new(pool)
        }
    }

    /// The runtime this store's work runs on.
    ///
    /// The caller's current runtime first, then the handle captured at construction,
    /// and only then an error. Current-first is ADR-0081's, on ADR-0022 §9: a store that
    /// outlives its runtime hops onto the live one, not the dead one's closed tasks.
    ///
    /// # Errors
    ///
    /// [`PostgresEventStoreError::NoRuntime`] when there is no runtime in either
    /// place.
    fn runtime(&self) -> Result<Handle, PostgresEventStoreError> {
        Handle::try_current()
            .ok()
            .or_else(|| self.runtime.clone())
            .ok_or(PostgresEventStoreError::NoRuntime)
    }

    /// Runs `work` on this store's runtime and waits for it.
    ///
    /// Every method that touches the server goes through here, so that "which
    /// thread am I on" is answered once rather than at four call sites.
    async fn on_runtime<T, F>(&self, work: F) -> Result<T, PostgresEventStoreError>
    where
        F: Future<Output = Result<T, PostgresEventStoreError>> + Send + 'static,
        T: Send + 'static,
    {
        self.runtime()?
            .spawn(work)
            .await
            .map_err(PostgresEventStoreError::Worker)?
    }

    /// Replaces the database's persisted identity with a freshly minted one,
    /// and returns it.
    ///
    /// # When a deployment invokes this
    ///
    /// **After a `pg_restore`, a point-in-time recovery, a promoted replica that
    /// lost acknowledged writes, or any other copy of this store's database.**
    /// This store mints its identity once, in migration 1, and keeps it. A copy
    /// brings that row back together with an older position sequence, and would
    /// then re-issue [`EventId`]s it has already issued for different events,
    /// which a replication peer drops as already seen, with no error anywhere.
    /// VT-6 permits mint-once only for an adapter that can detect a restore,
    /// **or** whose deployment is documented to invoke a re-mint. Nothing
    /// measured here can detect a restore into the same database, so this
    /// operation is the second half of that permission rather than a
    /// convenience (ADR-0086). Minting afresh on every open was considered and
    /// declined there.
    ///
    /// Stop every writer to the copy first, call this, then resume appends.
    /// The crate root's *After a restore, re-mint before the first append* is
    /// the procedure in full.
    ///
    /// # Handles
    ///
    /// No handle holds a copy of the identity: every append reads the row
    /// inside its own transaction. So a handle built or cloned before this call,
    /// in this process or another, stamps the new identity on its next append,
    /// and nothing has to be restarted.
    ///
    /// An append racing this call may stamp the retired identity. Where no
    /// restore happened that is harmless: the re-mint does not rewind the
    /// sequence, so the row still takes a position the retired identity never
    /// stamped. After a restore it is not, because the restore rewound the
    /// sequence, and such a row pairs the retired identity with a position the
    /// original store has already issued under it. That is why every writer
    /// must be stopped before this call, not merely before the next append.
    ///
    /// # What it does not change
    ///
    /// Events already in the database keep the identity they were stamped with,
    /// which is correct: they were written by the incarnation being retired. A
    /// re-mint when no restore happened breaks nothing; it only starts a new
    /// origin for later events.
    ///
    /// It applies no migration. Like every other method here, it acts on
    /// whatever schema the pool's `search_path` resolves to, and refuses
    /// rather than minting into a schema migration 1 never ran on. So a dump
    /// an older build took is restored, then migrated, then re-minted.
    ///
    /// # Errors
    ///
    /// * [`PostgresEventStoreError::SchemaNeedsMigration`] or
    ///   [`PostgresEventStoreError::UnsupportedSchemaVersion`] on the handle's
    ///   first use, if the schema is not the one this build writes.
    /// * [`PostgresEventStoreError::MissingIdentity`] if `store_meta` has no
    ///   `store_id` row, which a migrated schema always has. No row is
    ///   created.
    /// * [`PostgresEventStoreError::MalformedIdentity`] if the minted row does
    ///   not read back as sixteen bytes.
    /// * [`PostgresEventStoreError::Driver`] if the server refuses the
    ///   statement, and [`PostgresEventStoreError::NoRuntime`] or
    ///   [`PostgresEventStoreError::Worker`] as for every other operation.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use happenstance_postgres::error::PostgresEventStoreError;
    /// use happenstance_postgres::event_store::PostgresEventStore;
    /// use happenstance_postgres::sqlx::PgPool;
    ///
    /// # async fn after_restore(pool: PgPool) -> Result<(), PostgresEventStoreError> {
    /// // Every writer to the restored copy is stopped.
    /// let store = PostgresEventStore::new(pool);
    /// let _new_identity = store.remint_identity().await?;
    /// // Appends may resume, through this handle or any other.
    /// # Ok(())
    /// # }
    /// ```
    pub async fn remint_identity(&self) -> Result<StoreId, PostgresEventStoreError> {
        self.require_schema().await?;
        let pool = self.pool.clone();
        let stored: Option<Vec<u8>> = self
            .on_runtime(async move {
                sqlx::query_scalar(REMINT_SQL)
                    .fetch_optional(&pool)
                    .await
                    .map_err(PostgresEventStoreError::from)
            })
            .await?;
        identity_from_row(stored)
    }

    /// Refuses a batch that exceeds one of this store's stated ceilings.
    ///
    /// Checked before the transaction opens, so an over-limit batch costs no
    /// round trip. Reported as [`AppendError::ExceedsStoreLimit`] and never as
    /// `Store`: a sync runner has to tell "this will never fit here, park it"
    /// from "the disk is full, retry", and flattening the two into a driver
    /// error destroys the distinction. Truncation is forbidden outright.
    fn check_ceilings(events: &[Event]) -> Result<(), AppendError<PostgresEventStoreError>> {
        exceeded(events.len(), events).map_or(Ok(()), |(limit, len)| {
            Err(AppendError::ExceedsStoreLimit { limit, len })
        })
    }

    /// The pool this store reads and writes through.
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// The stream [`read`](SendEventStore::read) answers with, by its name.
    fn read_stream(&self, query: &Query, options: ReadOptions) -> PgReadStream {
        PgReadStream::new(
            self.pool.clone(),
            self.runtime.clone(),
            self.visibility,
            self.schema.clone(),
            query,
            options,
        )
    }
}

// `SendEventStore`, not `EventStore`. A `PgPool` is `Send + Sync` and every
// future below crosses threads happily; implementing the `Send` flavour gives
// the bare one for free, and the implication runs only in that direction.
impl SendEventStore for PostgresEventStore {
    type Error = PostgresEventStoreError;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> + Send {
        // `read` is not `async`, so acquiring a connection is deferred into the
        // stream's first poll, and the laziness stops being a nicety and
        // becomes load-bearing.
        self.read_stream(query, options)
    }

    /// Appends a batch and returns the position of its last event.
    ///
    /// # What `Ok(P)` does and does not promise
    ///
    /// It promises that the batch is committed, at positions ending at *P*, and
    /// that the append condition held when it was evaluated.
    ///
    /// It does **not** promise that the next [`head`](SendEventStore::head) is
    /// at or above *P*, and it does not promise that a read issued immediately
    /// afterwards contains what was just written. This store reports a
    /// visibility frontier, the frontier trails the positions it has already
    /// assigned, and **read-your-own-writes does not hold**.
    ///
    /// That is a documented **capability limit** of this adapter rather than a
    /// bug to report: there is no setting that turns it off, and the staleness
    /// is bounded by the longest open write transaction anywhere on the
    /// cluster — measured at a median of 0.593 ms with no holder, and 4,799 ms
    /// behind a five-second write transaction held in an unrelated database. A
    /// caller who needs the position immediately should keep the one this method
    /// returned rather than reading it back; the crate root explains why reading
    /// it back is not available here.
    ///
    /// # Errors
    ///
    /// [`AppendError::NoEvents`] for an empty batch, refused before the
    /// condition is evaluated; [`AppendError::ExceedsStoreLimit`] for a batch
    /// over one of this store's stated ceilings, refused before anything reaches
    /// the wire; [`AppendError::ConditionViolated`] when the condition found a
    /// matching event, which is not an adapter failure;
    /// [`AppendError::Busy`] when the server's `lock_timeout` ran out while this
    /// append waited for another writer, which aborted it whole and so wrote
    /// nothing; and [`AppendError::Store`] for anything else the driver or
    /// this adapter reports, a deadlock (`40P01`) and a connection lost around
    /// the commit included.
    ///
    /// # How long it waits
    ///
    /// A conditional append waits for every append in flight that shares a type
    /// or tag with its condition, and those wait for it. One append holds its
    /// locks for a single round trip's work on the server. Postgres waits for a
    /// lock without limit unless `lock_timeout` is set, so set it on the pool's
    /// connections if a caller needs an answer by a deadline.
    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        // Step 1, before anything else touches the server. ES-18's rule
        // `empty_batch_is_refused_before_the_condition_is_evaluated` is explicit
        // that this precedes condition evaluation, so a zero-event call is never
        // an expensive no-op — and `events` stays borrowed, never collected to
        // satisfy the signature.
        if events.is_empty() {
            return Err(AppendError::NoEvents);
        }

        // Step 2, still before the wire. A ceiling refusal is
        // `ExceedsStoreLimit`, never `Store`: a sync runner has to be able to
        // tell "this will never fit here, park it" from "the disk is full,
        // retry", and flattening the two into a driver error destroys that.
        Self::check_ceilings(events)?;

        // Owned, because the future crosses onto another runtime and must be
        // `'static`. `Event` is `Bytes`-backed, so the clone is a refcount bump
        // per event rather than a copy of the payload.
        let pool = self.pool.clone();
        let owned: Vec<Event> = events.to_vec();
        let condition = condition.cloned();
        let recorded_at = now();

        match self
            .on_runtime(async move {
                writer::append(&pool, &owned, condition.as_ref(), recorded_at).await
            })
            .await
            .map_err(AppendError::Store)?
        {
            AppendOutcome::Committed(last) => Ok(last),
            // A condition violation is not an adapter failure, which is why
            // neither error enum in this crate carries a variant for it. It
            // travels as the contract's own `AppendError::ConditionViolated`.
            AppendOutcome::Violated(at) => {
                Err(AppendError::ConditionViolated(ConditionViolated::at(at)))
            }
            // The server aborted the append whole, so nothing was written —
            // which is what lets this be `Busy` rather than `Store`.
            AppendOutcome::Busy(error) => Err(AppendError::Busy(error)),
        }
    }

    /// The highest position beneath this store's **visibility frontier**, or
    /// `None` when nothing is visible yet.
    ///
    /// # What a frontier is, and why it is not `max(position)`
    ///
    /// A head is a promise that nothing at or below it will appear later
    /// (ES-10). `max(position)` cannot make that promise here: `nextval()`
    /// allocates outside the transaction, so the highest position assigned can
    /// name a row whose predecessors are still in flight. Every writer therefore
    /// puts its rows in under a transaction id newer than its positions, and the
    /// frontier is the highest row whose id is below
    /// `pg_snapshot_xmin(pg_current_snapshot())` — the transaction id below
    /// which nothing can still be running. Everything beneath that row has
    /// settled, and that is what this method reports.
    ///
    /// The frontier legitimately **trails** the position
    /// [`append`](SendEventStore::append) just returned, so
    /// **read-your-own-writes does not hold** and this crate does not claim it;
    /// ES-30's `head_is_the_highest_visible_position` asserts a *bound* rather
    /// than an equality precisely to admit that. How far it trails is bounded by
    /// the longest open write transaction anywhere on the cluster — a median of
    /// 0.593 ms with no holder, and 4,799 ms behind a five-second write held in
    /// an unrelated database, against an unguarded arm unaffected by the same
    /// hold at 0.595 ms. A documented **capability limit**, not a tuning knob:
    /// nothing an operator configures moves it.
    ///
    /// # Errors
    ///
    /// The adapter's own error if the query fails, or if a stored position
    /// cannot be decoded — which is a corrupt store and is deliberately not
    /// spelled the same way as an empty one.
    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        self.require_schema().await?;
        let pool = self.pool.clone();
        let predicate = self.visibility.predicate();
        let highest: Option<i64> = self
            .on_runtime(async move {
                sqlx::query_scalar(&format!(
                    "SELECT max(position) FROM event WHERE {predicate}"
                ))
                .fetch_one(&pool)
                .await
                .map_err(PostgresEventStoreError::from)
            })
            .await?;

        // `transpose`, not `and_then`: a stored value that fails to decode is a
        // corrupt store and must not be spelled the same way as an empty one.
        highest.map(position_from_row).transpose()
    }

    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        // # Held, not visible: ES-41's reading, settled by ADR-0095
        //
        // This asks whether the store *holds* an event, and under the frontier
        // mechanism that is a different question from whether `read` would yield
        // it: a committed row above the frontier is held but invisible. ES-41
        // reads it as held, and this answer is what the clause now requires.
        //
        // **This method answers `true` for a held-but-invisible row** — it does
        // **not** carry the frontier predicate. It agrees with the append
        // condition, which ES-25 evaluates over what the store holds, and with
        // VT-8's uniqueness on the origin pair. Answering `false` would let an
        // ingest try to write again an event the store already holds; answering
        // `true` makes this method briefly disagree with `read`, and that
        // disagreement resolves itself as the frontier advances.
        //
        // `contains_event_id_reports_a_held_row_above_the_frontier` checks it:
        // the fixture holds the frontier below a committed row and the rule
        // requires `true`. `FrontierFilteredMembershipStore`, the probe with
        // the predicate copied in, is the testkit's mutant that fails it.
        self.require_schema().await?;
        let store = id.store().to_bytes().to_vec();
        let position = as_i64(id.position());
        let pool = self.pool.clone();
        let found: Option<i32> = self
            .on_runtime(async move {
                sqlx::query_scalar(
                    "SELECT 1 FROM event WHERE origin_store = $1 AND origin_position = $2",
                )
                .bind(store)
                .bind(position)
                .fetch_optional(&pool)
                .await
                .map_err(PostgresEventStoreError::from)
            })
            .await?;
        Ok(found.is_some())
    }
}

/// An origin identity in the shape the schema stores, checked once.
///
/// The only way to build one is [`TryFrom<EventId>`], which refuses a
/// position past `i64::MAX`, so the writer never re-checks it and never
/// saturates it. [`as_i64`] saturates, and saturating here would write two
/// origins at `i64::MAX` and report the second as a re-delivery.
#[cfg(feature = "sync")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StoredOrigin {
    store: StoreId,
    position: i64,
}

#[cfg(feature = "sync")]
impl TryFrom<EventId> for StoredOrigin {
    type Error = PostgresEventStoreError;

    fn try_from(id: EventId) -> Result<Self, Self::Error> {
        let position = i64::try_from(id.position().get()).map_err(|_| {
            PostgresEventStoreError::OriginPositionOutOfRange {
                position: id.position(),
            }
        })?;
        Ok(Self {
            store: id.store(),
            position,
        })
    }
}

/// The first of this store's ceilings that a write of `len` events, or one of
/// `events`, exceeds, with the magnitude that exceeded it.
///
/// One policy for both write paths, checked in one order: the batch's length,
/// then each event's data, then its tags.
fn exceeded<'e>(
    len: usize,
    events: impl IntoIterator<Item = &'e Event>,
) -> Option<(StoreLimit, usize)> {
    if len > PostgresEventStore::MAX_EVENTS_PER_BATCH {
        return Some((StoreLimit::EventsPerBatch, len));
    }
    events.into_iter().find_map(|event| {
        if event.data().len() > PostgresEventStore::MAX_EVENT_DATA_LEN {
            Some((StoreLimit::EventDataLen, event.data().len()))
        } else if event.tags().len() > PostgresEventStore::MAX_TAGS_PER_EVENT {
            Some((StoreLimit::TagsPerEvent, event.tags().len()))
        } else {
            None
        }
    })
}

/// Decodes a stored `bigint` into a [`SequencePosition`].
///
/// `bigint` is signed and admits `0`; `SequencePosition` is a `NonZeroU64`. The
/// rejected alternative is `SequencePosition::new(stored.unsigned_abs())`, which
/// reads like a guard and accepts every negative value, turning a stored `-3`
/// into position 3.
pub(crate) fn position_from_row(stored: i64) -> Result<SequencePosition, PostgresEventStoreError> {
    u64::try_from(stored)
        .ok()
        .and_then(SequencePosition::new)
        .ok_or(PostgresEventStoreError::PositionOutOfRange { value: stored })
}

/// This store's identity row, as every read of it is spelled.
const IDENTITY_SQL: &str = "SELECT v FROM store_meta WHERE k = 'store_id'";

/// The re-mint: migration 1's insert turned into an update, so the row it
/// writes is the only row it can touch, plus the value read back.
///
/// An `UPDATE` rather than an upsert. A schema with no row is a schema
/// migration 1 never ran on, and minting into it would hide that.
const REMINT_SQL: &str =
    "UPDATE store_meta SET v = uuid_send(gen_random_uuid()) WHERE k = 'store_id' RETURNING v";

/// Decodes the `store_meta` value a read or the re-mint returned.
///
/// # Errors
///
/// [`PostgresEventStoreError::MissingIdentity`] for no row, which means
/// migration 1 has not been applied, and
/// [`PostgresEventStoreError::MalformedIdentity`] for a value that is not
/// sixteen bytes. Neither is spelled as a driver error, because "the schema is
/// not there" and "the server refused the query" send a reader to different
/// places.
fn identity_from_row(stored: Option<Vec<u8>>) -> Result<StoreId, PostgresEventStoreError> {
    stored_store_id(&stored.ok_or(PostgresEventStoreError::MissingIdentity)?)
}

/// Decodes sixteen stored bytes as a [`StoreId`]: this store's own identity
/// through [`identity_from_row`], and a stored `origin_store` on the ingest
/// path. The one place a `StoreId` is read back from this schema.
///
/// # Errors
///
/// [`PostgresEventStoreError::MalformedIdentity`] when it is not sixteen bytes.
fn stored_store_id(stored: &[u8]) -> Result<StoreId, PostgresEventStoreError> {
    let bytes: [u8; 16] = stored
        .try_into()
        .map_err(|_| PostgresEventStoreError::MalformedIdentity { len: stored.len() })?;
    Ok(StoreId::from_bytes(bytes))
}

/// A position as the `bigint` the schema stores.
fn as_i64(position: SequencePosition) -> i64 {
    i64::try_from(position.get()).unwrap_or(i64::MAX)
}

/// The wall clock, in the units [`RecordedAt`] carries.
fn now() -> RecordedAt {
    use std::time::{SystemTime, UNIX_EPOCH};

    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        });
    RecordedAt::from_millis(millis)
}

#[cfg(test)]
mod tests {
    use super::{PostgresEventStore, PostgresEventStoreError, writer};
    use happenstance_core::EventStore;

    /// Constraint 4: generic code binds the *bare* flavour, and a `Send`
    /// implementer must satisfy it. Instantiating the bound at this concrete
    /// store is what checks that `trait_variant`'s derivation actually reached
    /// this impl — an uninstantiated generic proves nothing.
    #[test]
    fn send_flavour_satisfies_the_bare_bound() {
        fn assert_event_store<S: EventStore>() {}
        assert_event_store::<PostgresEventStore>();
    }

    /// The store itself must cross threads, or the pool buys nothing.
    #[test]
    fn store_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<PostgresEventStore>();
    }

    /// A server error carrying nothing but a `SQLSTATE`, which is all a
    /// classifier reads. `sqlx` offers no public constructor for a real one, and its
    /// `DatabaseError` trait is public precisely so a driver-shaped error can be
    /// supplied from outside.
    #[derive(Debug)]
    struct Sqlstate(&'static str);

    impl core::fmt::Display for Sqlstate {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            write!(f, "scripted SQLSTATE {}", self.0)
        }
    }

    impl std::error::Error for Sqlstate {}

    impl sqlx::error::DatabaseError for Sqlstate {
        fn message(&self) -> &'static str {
            "scripted"
        }

        fn code(&self) -> Option<std::borrow::Cow<'_, str>> {
            Some(std::borrow::Cow::Borrowed(self.0))
        }

        fn as_error(&self) -> &(dyn std::error::Error + Send + Sync + 'static) {
            self
        }

        fn as_error_mut(&mut self) -> &mut (dyn std::error::Error + Send + Sync + 'static) {
            self
        }

        fn into_error(self: Box<Self>) -> Box<dyn std::error::Error + Send + Sync + 'static> {
            self
        }

        fn kind(&self) -> sqlx::error::ErrorKind {
            sqlx::error::ErrorKind::Other
        }
    }

    /// A driver error carrying `code` as its `SQLSTATE`. Shared with the
    /// ingest module's tests, which classify one per code.
    pub(super) fn server(code: &'static str) -> PostgresEventStoreError {
        PostgresEventStoreError::Driver(sqlx::Error::Database(Box::new(Sqlstate(code))))
    }

    /// Whether a write path would report a server error of `code` as busy.
    fn reported_as_busy(code: &'static str) -> bool {
        match server(code) {
            PostgresEventStoreError::Driver(error) => writer::is_lock_timeout(&error),
            other => panic!("a scripted error is the driver's: {other:?}"),
        }
    }

    /// `lock_timeout` running out is `Busy`: the append waited for another
    /// writer and wrote nothing. `a_lock_timeout_is_busy` holds the shipped
    /// store to it against a server.
    #[test]
    fn a_wait_that_outlives_the_lock_timeout_is_busy() {
        assert!(reported_as_busy("55P03"));
    }

    /// A `40001` is not `Busy`, and is not retried here either: no statement
    /// this crate sends runs `SERIALIZABLE`, so one means a session this store
    /// did not set up, and the caller sees it.
    #[test]
    fn a_serialisation_failure_is_not_busy() {
        assert!(!reported_as_busy("40001"));
    }

    /// Any other `SQLSTATE` — a deadlock is the nearest — is not reclassified:
    /// it returns as an error, which `append` reports as `Store`.
    #[test]
    fn another_sqlstate_is_returned_at_once_and_not_as_busy() {
        assert!(!reported_as_busy("40P01"));
    }

    /// #420: the one `INSERT` names `write_group` as its ninth column, so a
    /// write records its group in the statement that writes it and no follow-up
    /// `UPDATE` can be forgotten; and `xact_id` as its tenth, which has no
    /// default since migration 5.
    ///
    /// **Named wrong statement:** the eight-column `INSERT` this crate sent
    /// before migration 3, which leaves every appended row `NULL` and so a
    /// group of one. And there is only one: a second `INSERT` anywhere in the
    /// migration would be a second write path (VT-10).
    #[test]
    fn the_insert_binds_a_write_group_on_every_row() {
        let flat = crate::migration::MIGRATION_5
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(flat.matches("INSERT INTO event (").count(), 1, "{flat}");
        assert!(
            flat.contains(
                "INSERT INTO event ( position, event_type, data, metadata, tags, origin_store, \
                 origin_position, recorded_at, write_group, xact_id ) \
                 SELECT n.p, n.t, n.d, n.m, new_tags[n.a : n.b], n.s, n.o, n.r, new_group, \
                 pg_current_xact_id() "
            ),
            "{flat}"
        );
    }
}

// `happenstance-sync`'s ingest port over the writer above (#108). A child
// module so it reaches this module's private writer without widening it, and
// behind `sync`, off by default: see its module docs.
#[cfg(feature = "sync")]
mod ingest;

// The write-group port (#420, SY-39): the log read back in the writes that
// made it, and the stamp an ingested group's rows take. A child for the
// reason `ingest` is one, and behind `sync` with it; the column it reads is
// written unconditionally, by migration 5's `event_write`.
#[cfg(feature = "sync")]
mod write_group;

// The write path both ports share (#586): an append in one server call, and the
// rows of an ingest.
mod writer;
use writer::AppendOutcome;

// The identity read with no feature (#485): what a typed view's `Source` is
// built from. A child for `ingest`'s reason, and declared down here for the
// line numbers above.
mod identity;

// The schema version a handle holds its database to (#579), a child and down
// here for the same two reasons.
mod schema;
pub(crate) use schema::SchemaCheck;
