//! Neon serverless Postgres adapters for happenstance, over the one-shot `/sql`
//! HTTP endpoint.
//!
//! Use it where you cannot hold a connection: a Worker, an edge function, or any
//! host whose only way out is `fetch`. With a normal connection to Postgres,
//! Neon's included, `happenstance-postgres` is almost always the better choice.
//!
//! | Feature | On by default | What it adds |
//! | --- | --- | --- |
//! | `event-store` | yes | `NeonEventStore`, the log |
//! | `projection-store` | no | `NeonProjectionStore`, read models in the same database |
//! | `sync` | no | the store's half of replication, and `NeonSyncPeer` |
//! | `conformance` | no | what the conformance suites need, for tests only |
//!
//! # Usage
//!
//! You supply the HTTP client, as a [`SqlTransport`]. Any client will do, and
//! [`transport`] has what one owes this crate. Given one, and a database that
//! has been migrated:
//!
//! ```
//! use happenstance_core::{AppendCondition, Event, EventStore, Query, QueryItem};
//! use happenstance_core::{Tags, read_decision_model};
//! use happenstance_neon::{NeonConfig, NeonEventStore, SqlTransport};
//!
//! async fn enrol<T: SqlTransport>(transport: T) -> Result<(), Box<dyn std::error::Error>> {
//!     let store = NeonEventStore::new(transport, NeonConfig::default());
//!
//!     let course = Tags::from_pairs([("course", "c1")])?;
//!     let query = Query::from_item(QueryItem::new(["StudentEnrolled"], course.clone())?);
//!     let (enrolled, last_seen) = read_decision_model(&store, &query).await?;
//!
//!     if enrolled.len() < 30 {
//!         let event = Event::new("StudentEnrolled", &b"{\"student\":\"s1\"}"[..])?.with_tags(course);
//!         let condition = AppendCondition::new(query).after_every_guard_opt(last_seen);
//!         store.append(&[event], Some(&condition)).await?;
//!     }
//!     Ok(())
//! }
//! ```
//!
//! [`migration::event_log_request`] makes the log's tables, in one request. The
//! README has what an upgrade needs on top.
//!
//! # Limits
//!
//! An append over one of the first three is refused as
//! `AppendError::ExceedsStoreLimit`, and nothing of it is written:
//!
//! | Limit | Value |
//! | --- | --- |
//! | bytes of `data` on one event | 131,072 |
//! | tags on one event | 128 |
//! | events in one append | 128 |
//! | one response | 64 MiB ([`MAX_RESPONSE_BYTES`]) |
//!
//! **A read can lag behind an append.** The endpoint is PostgreSQL, so a read
//! stops at the visibility frontier `happenstance-postgres` documents, and waits
//! there while a write transaction stays open anywhere on the same server. An
//! event you just appended may not be in the next read.
//!
//! **Reads and appends are ordered within one transport value.** `append` waits
//! on [`SqlTransport::reads_settled`] until every read the same transport sent
//! earlier has been **answered**. An answer follows execution, so the read's
//! snapshot precedes the write (ADR-0087). Two transports are not ordered
//! against each other.
//!
//! **What a dropped `append` future does** is answered in `event_store`'s
//! `# Cancellation` section. The short version: it may already have committed,
//! and this crate owns no client that could tell you.
//!
//! # How we know it works
//!
//! The conformance suite passes against a **live Neon endpoint** (PostgreSQL 18.6
//! behind the pooler), event store and projection store both, including the
//! concurrency family at `CONTENDERS = 64`. The fixture declines
//! `READ_YOUR_OWN_WRITES`, because of the lag above. That would hold over a direct
//! connection too: it is about the server, and the ordering above is about the
//! transport.
//!
//! # It owns no HTTP client
//!
//! [`SqlTransport`] is a two-method trait and [`NullTransport`] is the only
//! implementation in `src/`. See the [`transport`] module for why: a real client
//! needs a TLS stack on the host and `wasm-bindgen`'s `fetch` on `wasm32`, they
//! are two different clients, and neither is what this crate is here to prove.
//!
//! The conformance suite reaches the live endpoint through a `hyper` + `rustls`
//! transport that lives in `tests/`, as a **`[dev-dependencies]`** and never as a
//! feature. That distinction is load-bearing rather than tidy: `cargo xtask ci`
//! runs `cargo hack check -p happenstance-neon --target wasm32-unknown-unknown
//! --feature-powerset --no-dev-deps`, a feature is not target-scoped, and a
//! `live-transport` feature would therefore be switched on for `wasm32` and fail
//! to build. Dev-dependencies are invisible to that powerset and to the MSRV
//! job's `--no-dev-deps` check, so the client reaches no consumer's graph, no
//! feature combination and no licence surface.
//!
//! What that still costs is recorded honestly: the crate demonstrates a
//! licence-clean client for the **host**, and not for `wasm32`. The shape above
//! it does not need to know which one it has.
//!
//! # What this adapter is an instrument for
//!
//! It is deliberately the **least capable** store in the workspace, and it is in
//! the tree to sit at the far end of the transport axis from `MemoryEventStore`,
//! a `RefCell` store, rusqlite and a Durable Object — all of which serialise
//! their writers behind a lock and can hold a transaction open across a decision.
//! Neon's `/sql` endpoint can do none of that:
//!
//! | | |
//! |---|---|
//! | connection | none — every request is authenticated and routed on its own |
//! | transaction handle | none — no `BEGIN` that a later request can join |
//! | cursor | none — a result set is one buffered JSON document |
//! | round trips | one per operation, and one per page of a read |
//! | response cap | 64 MiB, hard ([`MAX_RESPONSE_BYTES`]) |
//!
//! The one thing it *does* offer is a **non-interactive** transaction: an array
//! of statements executed server-side inside one `BEGIN`/`COMMIT`, at a chosen
//! isolation level, in a single round trip. Atomic, and unable to branch. Every
//! capability limit below follows from that distinction.
//!
//! # The trap this crate exists to spring
//!
//! An `append` that probes for a condition violation and then writes, in two
//! **round trips**, type-checks against
//! [`EventStore`](happenstance_core::EventStore) perfectly.
//! `ProbeThenWriteStore` is that implementation, written out in full and compiled
//! only for this crate's tests, so the compiling call site can be pointed at. It is
//! also silently wrong here: two round trips are two implicit transactions, with a
//! network-latency-wide window between them and no snapshot spanning it. A conflicting
//! append committed inside that window is invisible to the probe and unopposed by the insert.
//!
//! A shape table that recorded only `error[E….]` would therefore rank this crate
//! the most compatible adapter in the workspace. It is the least. The limits that
//! matter here are not type errors.
//!
//! # Can the condition and the write collapse into one statement?
//!
//! **Yes, into one call of a function that takes locks first.** The two simpler
//! shapes were measured, and both are wrong.
//!
//! A single CTE that probes and inserts is one statement on one snapshot, and is
//! wrong. `Neon-Batch-Isolation-Level` is honoured only on a request carrying
//! **two or more** statements, so the CTE runs at `READ COMMITTED`, where two
//! racers both find no conflict and both insert. That is the lost update
//! `ProbeThenWriteStore` exists to name.
//!
//! A two-statement batch at `SERIALIZABLE` is wrong too. `SERIALIZABLE` sees only
//! transactions at its own level, so an append without a condition, or an ingest,
//! can land beside a condition it broke (#571).
//!
//! An append is one call of a function migration 5 installs. It takes a lock
//! for each type and tag, reads the condition on a snapshot newer than those
//! locks, and writes, all in the server and in one round trip. `READ COMMITTED` is
//! the level that is right at, so one statement is enough (ADR-0121).
//!
//! # What it costs a caller
//!
//! An append with a condition waits for every writer of the tag each query item
//! names, or of its event types if it names no tag, and they wait for it. Appends
//! without a condition do not wait for each other, unless one writes more
//! different tags and types than half of the server's
//! `max_locks_per_transaction`. That one waits for every writer. Name the
//! narrowest tag a decision has.
//!
//! No append is sent twice. If a `lock_timeout` runs out while one waits, the
//! answer is `AppendError::Busy` and nothing was written. A wait counts against
//! your transport's own timeout, and running out of that one is a failure and not
//! `Busy`, because it leaves the append's outcome unknown.
//!
//! **An `INSERT` of your own into the event table has to go through these
//! functions too**, and an `UPDATE` of it needs every writer stopped. The comments
//! in `migrations/0005_schema_version.sql` of `happenstance-postgres`, whose
//! functions these mirror, say why.
//!
//! # After a branch or a restore, re-mint before the first append
//!
//! This store's identity, the `StoreId` half of every `EventId` it mints, is
//! one row that migration 1 writes once. A Neon branch that is created, reset
//! or restored, like a `pg_restore` or a point-in-time recovery, carries its
//! parent's identity together with an older position sequence, and would then
//! re-issue `EventId`s the parent has already issued, which replication drops
//! silently (VT-6). Stop every writer to the copy, then re-mint it with
//! `NeonEventStore::remint_identity`, or run
//! [`migration::remint_statement`]'s text against it from the tooling that
//! makes the branch. For the default [`NeonConfig`] that text is:
//!
//! ```sql
//! UPDATE "public"."store_meta" SET v = uuid_send(gen_random_uuid()) WHERE k = 'store_id' RETURNING encode(v, 'base64') AS store_id
//! ```
//!
//! Then resume appends. No restart is needed: every append reads the row inside
//! its own statement, and inserts nothing, refusing with
//! [`NeonError::MissingIdentity`], when the row is absent. An ingest refuses the
//! same way and writes neither the foreign events nor their compensation.
//!
//! ADR-0086 §7.2 proposed a join against the meta row inside the shared stamp,
//! so that an absent row yields zero rows. That stamp also writes an ingest's
//! compensation, where a join would drop the compensation silently and leave
//! the foreign event it answers committed alone. So the stamp stays a scalar
//! subquery, and each writer that uses it is guarded by an `EXISTS` on the same
//! row in the same statement instead: an append inserts nothing without it, and
//! an ingest gates its compensation on it and is refused whole by its second
//! statement. A branch is made by
//! the platform's control plane rather than by this crate, so put the statement
//! in whatever tooling makes branches. Minting afresh on every open was
//! considered and declined (ADR-0086): a Workers deployment builds a store per
//! request, and would mint an identity per request.
//!
//! # Which flavour, and which claim
//!
//! `NeonEventStore` implements the **bare**
//! [`EventStore`](happenstance_core::EventStore), and `NeonProjectionStore` the
//! bare `ProjectionStore`. The crate compiles for the host target and for
//! `wasm32-unknown-unknown`, *implementing
//! the bare flavour on each*. That is not the same claim as satisfying both
//! flavours: the contract crate's implication table runs one way only, so nothing
//! here satisfies `SendEventStore`, on either target, even where the transport
//! happens to be `Send`.

// `--cfg docsrs` is set by this crate's `[package.metadata.docs.rs]`, and it is
// what makes the `doc(cfg(...))` badges below render a feature gate rather than
// nothing. The manifest asserted that was happening while neither the feature
// nor a single attribute existed, so every gated item rendered as ordinary API.
#![cfg_attr(docsrs, feature(doc_cfg))]
#![doc(html_no_source, /* one line: rustfmt keeps a commented list whole, and the lines below are cited by number */ html_logo_url = "https://raw.githubusercontent.com/Wet-Ink-Corporation/happenstance/main/assets/brand/favicon.svg", html_favicon_url = "https://raw.githubusercontent.com/Wet-Ink-Corporation/happenstance/main/assets/brand/favicon.svg")]

pub mod config;
pub mod error;
pub mod migration;
pub mod transport;
pub mod wire;

#[cfg(feature = "event-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "event-store")))]
pub mod event_store;

mod insert_sql;
#[cfg(feature = "event-store")]
mod query_sql;

#[cfg(feature = "projection-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "projection-store")))]
pub mod projection_store;

/// Re-exported for ADR-0044's reason. That decision excluded this crate
/// expressly because it was then *"a `publish = false` skeleton whose bodies are
/// `todo!()`"* — both halves of that predicate are now false.
///
/// `happenstance_core` because the contract is in this crate's public
/// signatures: `impl EventStore for NeonEventStore` names `Query`,
/// `ReadOptions`, `SequencedEvent`, `Event`, `AppendCondition` and `AppendError`.
///
/// `serde_json` because it is in the public surface three times over, and once
/// as a **field**: [`SqlStatement::params`] is a `Vec<serde_json::Value>`, which
/// a caller holds by construction rather than by calling anything;
/// [`SqlStatement::with_params`] takes one; and [`SqlRequest::body`] returns
/// `Result<Vec<u8>, serde_json::Error>`. A caller that cannot name the type
/// cannot build a statement at all.
///
/// Both dependencies are unconditional in this crate's manifest, so neither
/// needs a `cfg`.
pub use happenstance_core;
/// See [`happenstance_core`]'s note above.
pub use serde_json;

pub use config::NeonConfig;
pub use error::{NeonError, NeonSqlError};
pub use transport::{
    HttpResponse, IsolationLevel, MAX_RESPONSE_BYTES, NullTransport, NullTransportError,
    ReadLedger, ReadTicket, ReadsSettled, SqlRequest, SqlStatement, SqlTransport,
};

#[cfg(feature = "event-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "event-store")))]
pub use event_store::{NeonEventStore, NeonReadStream};

#[cfg(feature = "projection-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "projection-store")))]
pub use projection_store::{NeonProjectionStore, NeonWriteBatch};

/// Re-exported for the reason [`happenstance_core`] is, under the `sync`
/// feature: `impl IngestStore for NeonEventStore` puts the port's
/// `IngestGroup`, `Ingested`, `IngestError` and `Watermark` in this crate's
/// public signatures.
#[cfg(feature = "sync")]
#[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
pub use happenstance_sync;

// The sync peer (#131): one SQL request per pull and one per push. Declared
// last, below every line the specification and the decisions cite here.
#[cfg(feature = "sync")]
#[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
pub use event_store::{NeonPeerError, NeonSyncPeer};
