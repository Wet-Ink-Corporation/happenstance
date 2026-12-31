// The README's code block is compiled as a doctest and kept out of the rendered
// page. It uses both roles, so it needs both features (#594).
#![cfg_attr(
    all(doctest, feature = "projection-store"),
    doc = include_str!("../README.md")
)]
//! Postgres adapters for happenstance: an event store and a projection store.
//!
//! # From a pool to a read model
//!
//! Open a pool, migrate, and hand both stores to `happenstance`. Its `commit`
//! reads, decides and appends; its `run_projection` keeps a table of your own
//! up to date. `Seat`, `Seats` and `Taken` stand for your event, your decision
//! model and your projection. [`projection_store`] needs the
//! `projection-store` feature.
//!
//! ```no_run
//! # use happenstance::{bytes::Bytes, Codec, CodecError, DecisionModel, Delivered};
//! # use happenstance::{DomainEvent, EventType, Projection, ProjectionId, Tags};
//! # #[derive(serde::Serialize, serde::Deserialize)]
//! # enum Seat { Taken }
//! # const SEAT_TAKEN: EventType = EventType::from_static("SeatTaken");
//! # impl DomainEvent for Seat {
//! #     const EVENT_TYPES: &'static [EventType] = &[SEAT_TAKEN];
//! #     fn event_type(&self) -> EventType { SEAT_TAKEN }
//! #     fn tags(&self) -> Tags { Tags::empty() }
//! #     fn encode<C: Codec>(&self, c: &C) -> Result<Bytes, CodecError> { c.encode(self) }
//! #     fn decode<C: Codec>(c: &C, _: &EventType, d: &Bytes) -> Result<Self, CodecError> {
//! #         c.decode(d)
//! #     }
//! # }
//! # #[derive(Clone, Default)]
//! # struct Seats { scope: Tags, taken: u32 }
//! # impl DecisionModel for Seats {
//! #     type Event = Seat;
//! #     fn scope(&self) -> &Tags { &self.scope }
//! #     fn apply(&mut self, event: Seat) { match event { Seat::Taken => self.taken += 1 } }
//! # }
//! # #[derive(Debug)]
//! # struct Full;
//! # impl std::fmt::Display for Full {
//! #     fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("full") }
//! # }
//! # impl std::error::Error for Full {}
//! # struct Taken { id: ProjectionId, scope: Tags }
//! # #[cfg(feature = "projection-store")]
//! # impl Projection for Taken {
//! #     type Event = Seat;
//! #     type Store = happenstance_postgres::projection_store::PostgresProjectionStore;
//! #     type Error = happenstance_postgres::error::PostgresProjectionStoreError;
//! #     fn id(&self) -> &ProjectionId { &self.id }
//! #     fn scope(&self) -> &Tags { &self.scope }
//! #     async fn apply(
//! #         &mut self,
//! #         _: Delivered<Seat>,
//! #         batch: &mut happenstance_postgres::projection_store::PostgresProjectionBatch,
//! #     ) -> Result<(), Self::Error> {
//! #         batch.push("UPDATE seats_taken SET n = n + 1", []);
//! #         Ok(())
//! #     }
//! # }
//! # #[cfg(feature = "projection-store")]
//! # async fn walkthrough(
//! #     url: &str,
//! #     seats: Seats,
//! #     taken: &mut Taken,
//! #     retry: happenstance::Retry,
//! #     chunk: happenstance::Chunk,
//! # ) -> Result<(), Box<dyn std::error::Error>> {
//! use happenstance::{Json, Source, commit, run_projection};
//! use happenstance_postgres::event_store::PostgresEventStore;
//! use happenstance_postgres::migration;
//! use happenstance_postgres::projection_store::PostgresProjectionStore;
//! use happenstance_postgres::sqlx::PgPool;
//!
//! let pool = PgPool::connect(url).await?;
//! migration::apply(&pool).await?;
//! migration::apply_projection(&pool).await?;
//! let events = PostgresEventStore::new(pool.clone());
//! let views = PostgresProjectionStore::new(pool);
//!
//! let _outcome = commit(&events, seats, retry, |seats: &Seats| {
//!     if seats.taken < 30 { Ok(vec![Seat::Taken]) } else { Err(Full) }
//! })
//! .await?;
//!
//! let source = Source::new(&events, events.store_id().await?);
//! let done = run_projection(source, &views, taken, &Json, chunk).await?;
//! println!("applied {} events", done.applied);
//! # Ok(())
//! # }
//! ```
//!
//! That run may apply nothing yet: *What this store costs a caller* says why an
//! event can be committed and not yet readable. `examples/walkthrough.rs` in
//! this crate is the whole program, waiting for its event, and CI runs it
//! against a live server.
//!
//! **Two defects were fixed in 0.9.0**, and both needed concurrent writers. A
//! projection could miss an event for good
//! ([#570](https://github.com/Wet-Ink-Corporation/happenstance/issues/570)), and
//! a condition could fail to see another writer
//! ([#571](https://github.com/Wet-Ink-Corporation/happenstance/issues/571)). The
//! README's *Fixed in 0.9.0* says what to do about an older log.
//!
//! # Status
//!
//! The **event store is implemented**, and run rather than asserted: every gated
//! test passes against a live PostgreSQL 17.10, including the concurrency
//! family at `CONTENDERS = 64`. That is the first time an adapter in this
//! workspace has cleared that family against a store whose writers are **not**
//! serialised, which is the whole reason the crate is in the tree.
//!
//! **The projection store beside it is implemented too**, and the crate carries
//! no `todo!()` and no `#![allow(clippy::todo)]` any more — the allow left with
//! the last stub, which is the contract it was written under.
//!
//! It carries **two** projection stores, and they are not two ways of doing the
//! same thing. [`projection_store`]'s batch is an owned statement list replayed
//! at commit — the default an application reaches for, because it holds no
//! connection while `apply` runs. The skeleton
//! had declared `sqlx::Transaction<'static, Postgres>` instead, and that binding
//! could not be discharged while `begin` was total, synchronous and infallible;
//! a skeleton did not report it because `todo!()` has type `!` and coerces to
//! anything. ADR-0062 moved `begin` and the probe seam, and
//! [`live_projection_store`] is that binding discharged: a batch that **is** a
//! live transaction, at the far end of PS-2's batch-shape axis, passing the
//! suite there, and since ADR-0074 one that `run_projection` drives.
//!
//! **The crate shipped in `0.2.0`.** The release set was five, decided, and the
//! owner re-opened it on this crate's evidence at `e597c34`; the manifest carries
//! no `publish` key. This paragraph said the opposite until the release pass,
//! which would have told a docs.rs reader that the crate they were reading was
//! unpublished.
//!
//! **What a dropped `append` future does here is answered in
//! [`event_store`]'s `# Cancellation` section**, which ES-23 obliges this
//! adapter to carry. The short version, because a caller should not have to
//! click to learn it: the future cannot be cancelled and the batch may already
//! have committed.
//!
//! # Why this crate exists
//!
//! It is an instrument first and a target second. Every other adapter in the
//! workspace — `MemoryEventStore`, a `RefCell` store, rusqlite, a Durable
//! Object — assigns positions under a lock it holds until commit, so all four
//! satisfy the specification's ES-10 (*position order is visibility order*) for
//! free, and none of them votes for it. Postgres is the one shape on the roadmap
//! that can violate ES-10 **by construction**: `nextval()` allocates outside the
//! transaction, so a writer that took position 99 can commit after a writer that
//! took position 100, and a reader that has already seen 100 then watches 99
//! appear beneath it. `AppendCondition::after(100)` evaluates `99 <= 100` and
//! reports no violation, so the consistency boundary silently stops enforcing.
//!
//! This crate buys the invariant back rather than avoiding the shape, and the
//! next section is what that costs the caller.
//!
//! # What this store costs a caller
//!
//! Read this before choosing the adapter. Everything below is a **capability
//! limit** — a thing the store does not do — and not a defect to report, not a
//! setting, and not something an operator can tune down.
//!
//! ES-10 is bought with an order every writer keeps: it takes its transaction
//! id, then its positions, then writes its rows in a subtransaction, whose newer
//! id Postgres stamps on each row as `xmin`. A read finds the highest row whose
//! `xmin` is below every transaction still running, and admits everything up to
//! it: whoever drew a position beneath that row took an id before it did, and so
//! has finished too (ADR-0121). The order is kept by functions migration 5
//! installs. **An `INSERT` of your own into `event` has to go through them**, as
//! the comments in `migrations/0005_schema_version.sql` say, or readers can miss
//! what it writes and an append condition can be broken by it. **An `UPDATE` of
//! `event` needs every writer stopped.**
//!
//! **On the write side the cost is a wait.** An append takes a shared lock for
//! each event type and tag it writes, and an append with a condition takes an
//! exclusive one for a tag of each query item, or for the item's types if it has
//! no tag. Shared locks do not conflict, so appends without a condition do not
//! wait for each other. An append with one waits for every writer of that tag or
//! type, and they wait for it. An append holds its locks for one statement on the
//! server and one commit; an ingest holds them until its transaction commits,
//! over a few round trips. So put the narrowest tag a decision has in its
//! condition: a condition on event types alone queues every writer of those
//! types, and a condition on every event queues every writer.
//!
//! **A very wide batch queues every writer too.** A write of more different types
//! and tags than half of the server's `max_locks_per_transaction`, 32 of them
//! unless you raise it, takes one lock on the whole log instead of filling the
//! server's lock table.
//!
//! **An append is one round trip**, with a condition or without, on top of
//! whatever your pool does to check a connection and prepare a statement once.
//! It is two more on a database whose default isolation level is above `READ
//! COMMITTED`. A condition costs about half a millisecond on a log of a million
//! events. If very many events match it and none of the newest 1,024 does, it costs
//! up to a quarter of a second there, and less the nearer its `after` is to the end.
//!
//! The adapter never runs an append twice. If your `lock_timeout` runs out while
//! it waits, the answer is `AppendError::Busy`: nothing was written, and deciding
//! again is safe. With no `lock_timeout` set, it waits.
//!
//! Three read-side things follow, and the crate does not soften them.
//!
//! **`head()` reports a visibility frontier, not `max(position)`, and the
//! frontier trails the maximum.** A head is a promise that nothing at or below
//! it will appear later; `max(position)` cannot make that promise here, because
//! it can name a row whose predecessors are still uncommitted. So `head()`
//! returns the highest position beneath the frontier, which legitimately sits
//! below the highest position this store has already assigned. The conformance
//! rule for a head asserts a *bound* rather than an equality for exactly this
//! reason.
//!
//! **Read-your-own-writes does not hold, and is not claimed.** `append`
//! returning `Ok(P)` does **not** promise that the next `head()` is at or above
//! *P*, and a read issued immediately after a successful append may not contain
//! the event that append just wrote. Nothing is lost — the row is committed and
//! will become visible — but a workflow that writes and then reads back through
//! this store to confirm the write is not one this adapter serves.
//!
//! **Staleness is bounded by the longest open write transaction anywhere on the
//! cluster.** Not on this table and not in this database: any write transaction
//! held open by anything connected to the same server holds the frontier where
//! it is. A migration, a batch job, an idle-in-transaction connection or an
//! unrelated tenant is enough, and it is a bound a consumer of this crate
//! neither controls nor can necessarily observe.
//!
//! **What to budget for.** Sub-millisecond when nothing else is holding a write
//! transaction open, and **the whole remaining duration of the longest one that
//! is** otherwise. The remainder of the holder, not a fraction of it.
//!
//! Measured against this adapter, nine samples per cell: a median of 0.593 ms
//! with no holder, and 4,799 ms behind a five-second held write transaction
//! writing to its own unrelated table — while the same adapter with the
//! visibility predicate removed is unaffected by the identical hold, at
//! 0.595 ms. Same server, same hold, same load; only the predicate differs. So
//! the figure to plan for is whatever your cluster's longest write transaction
//! is, and if you cannot bound that, you cannot bound this.
//!
//! ```no_run
//! use happenstance_core::{Event, SendEventStore};
//! use happenstance_postgres::event_store::PostgresEventStore;
//!
//! # async fn confirm(
//! #     store: &PostgresEventStore,
//! #     events: &[Event],
//! # ) -> Result<(), Box<dyn std::error::Error>> {
//! let written = store.append(events, None).await?;
//!
//! // `written` is where the event landed. It is not a position `head()`
//! // promises to have reached, so this is a bound and never an equality —
//! // `head() == Some(written)` is the assertion a caller must not write.
//! assert!(store.head().await? <= Some(written));
//! # Ok(())
//! # }
//! ```
//!
//! Three other mechanisms were measured and lost, and naming them once is
//! cheaper than having them re-proposed: a serialised sequence table (0.062 of
//! baseline throughput at 64 writers) and a constant advisory lock (0.033) are
//! both correct and both buy ES-10 by deleting the reason to reach for Postgres,
//! while a tag-keyed advisory lock is nearly free (0.935) and lost on the
//! **invariant** rather than on cost — it buys a per-boundary property where
//! ES-10 states a global one. This store does take tag-keyed locks, for append
//! conditions and not for ES-10.
//! `references/adr/0024-position-visibility-mechanism.md` in this crate's
//! repository carries the argument and the measurements.
//!
//! # After a restore, re-mint before the first append
//!
//! This store's identity, the `StoreId` half of every `EventId` it mints, is
//! one row that migration 1 writes once. A `pg_restore`, a point-in-time
//! recovery, a promoted replica that lost acknowledged writes, or any other copy
//! brings that row back together with an older position sequence, and the copy
//! would then re-issue `EventId`s it has already issued, which replication drops
//! silently (VT-6). In this order:
//!
//! 1. Stop every process that appends to the copy.
//! 2. Re-mint the copy's identity, with `PostgresEventStore::remint_identity`
//!    or, from tooling that holds no store, the statement it runs:
//!    ```sql
//!    UPDATE store_meta SET v = uuid_send(gen_random_uuid()) WHERE k = 'store_id';
//!    ```
//! 3. Resume appends.
//!
//! Nothing has to be restarted. No handle keeps a copy of the identity: every
//! append reads the row inside its own transaction, so a handle opened before
//! step 2 stamps the new identity from its next append on. Step 1 is still
//! first, because a writer that runs between the restore and the re-mint stamps
//! the old identity onto a position the rewound sequence hands out again.
//! Events already in the database keep the identity they were stamped with,
//! which is correct. Minting afresh on every open was considered and declined
//! (ADR-0086): a pool outlives a `pg_restore`, so it would not close the gap.
//!
//! # Still open
//!
//! * **TLS.** Deliberately not selected, and the reason is measured rather than
//!   assumed. `sqlx`'s `tls-rustls` fails the workspace's `cargo deny` licence
//!   allowlist — not on `ring`, which is `Apache-2.0 AND ISC` and passes, but on
//!   `webpki-roots`, the Mozilla CA root bundle, which is `CDLA-Permissive-2.0`.
//!   A crate that connects to nothing does not need a TLS backend; a crate that
//!   connects to RDS or Neon does, and that is the point at which the allowlist
//!   has to either grow a data licence or the adapter has to take its roots from
//!   the platform trust store.
//!
//! # The naive arm is not API
//!
//! This crate carries a deliberately broken store: this adapter with the
//! visibility frontier taken out, which is the naive `nextval()` store ES-10
//! names in its `Rejects:`. It exists so that the rule this crate is built to
//! pass can be shown to reject something. It sits behind a **rustc cfg**,
//! `happenstance_naive_arm`, set only by a build's own
//! `RUSTFLAGS="-D warnings --cfg happenstance_naive_arm"`, and not behind a
//! Cargo feature. Until `0.4.0` it was the `naive-arm` feature, which any
//! manifest could turn on and docs.rs rendered. A cfg is out of every
//! manifest's reach and every feature powerset, it is never built by docs.rs,
//! and nothing under it is covered by this crate's semver promise.
//!
//! # Not the Neon adapter
//!
//! Neon's serverless driver speaks one-shot HTTP to a `/sql` endpoint: no
//! connection, no interactive transaction, no cursor. Everything below — a
//! pool, a task that outlives the poll that started it, a `Transaction` held
//! across awaits — is unavailable there. That is `happenstance-neon`, a separate crate
//! implementing the bare [`EventStore`](happenstance_core::EventStore), not a
//! feature of this one.

// `--cfg docsrs` is set by this crate's `[package.metadata.docs.rs]`, and it is
// what makes the `doc(cfg(...))` badges below render a feature gate rather than
// nothing. The manifest asserted that was happening while neither the feature
// nor a single attribute existed, so every gated item rendered as ordinary API.
#![cfg_attr(docsrs, feature(doc_cfg))]
#![doc(html_no_source, /* one line: rustfmt keeps a commented list whole, and the lines below are cited by number */ html_logo_url = "https://raw.githubusercontent.com/Wet-Ink-Corporation/happenstance/main/assets/brand/favicon.svg", html_favicon_url = "https://raw.githubusercontent.com/Wet-Ink-Corporation/happenstance/main/assets/brand/favicon.svg")]
pub mod error;

#[cfg(feature = "event-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "event-store")))]
pub mod event_store;

// Both roles' schemas live here, each item gated on its own feature. The module
// is reachable from either, because a `projection-store`-only build needs
// `apply_projection` and has no event log at all — and a module gated on
// `event-store` would have hidden it, which is the defect this line exists to
// avoid rather than a preference about layout.
#[cfg(any(feature = "event-store", feature = "projection-store"))]
pub mod migration;

#[cfg(feature = "event-store")]
mod query_sql;

#[cfg(feature = "projection-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "projection-store")))]
pub mod projection_store;

#[cfg(feature = "projection-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "projection-store")))]
pub mod live_projection_store;

#[cfg(feature = "event-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "event-store")))]
pub mod read_stream;

/// Re-exported so callers can build a pool without pinning their own `sqlx`
/// version against this crate's.
pub use sqlx;

/// Re-exported for ADR-0044's reason, and the trigger it named has arrived.
///
/// That decision states its own trigger as *"the moment `xtask/src/package.rs`'s
/// `reconcile` check would otherwise let the crate onto the registry without
/// it"*, and `0.2.0` is that moment. The contract is in this crate's public
/// signatures rather than merely behind them: `impl SendEventStore for
/// PostgresEventStore` names `Query`, `ReadOptions`, `SequencedEvent`, `Event`,
/// `AppendCondition` and `AppendError`, so a caller cannot use the store without
/// naming types it does not otherwise depend on. The dependency is
/// unconditional, so this needs no `cfg`.
pub use happenstance_core;

/// Re-exported for the same reason, under the `sync` feature: `impl
/// SendIngestStore for PostgresEventStore` puts the port's `IngestGroup`,
/// `Ingested`, `IngestError` and `Watermark` in this crate's public signatures.
#[cfg(feature = "sync")]
#[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
pub use happenstance_sync;
