//! Every event-store conformance rule, and the ingest family, run by `workerd`
//! inside a real Durable Object — the runtime `happenstance-cloudflare` exists for, rather than the
//! `node:sqlite` shim the gate runs it on.
//!
//! # Which kind of `publish = false` this is
//!
//! An **instrument**, never a release candidate. It is neither the unfinished
//! kind (`happenstance-sync`) nor the finished-and-held-back kind the workspace
//! has had and no longer has: it is a test harness that compiles to a Worker,
//! and nothing here is a consumer's API.
//!
//! # The shape, and the one thing it adds
//!
//! `object` (private, for the reason its own documentation gives) holds a
//! `#[durable_object]` class built the way a production class
//! is built — `SqlStorage::from_state` over the object's own state, handed to
//! `CloudflareEventStore` — and a fetch handler that runs one rule by name.
//! [`dispatch`] is the emitter, written under CF-23's extension point: it expands
//! [`for_each_event_store_rule!`](happenstance_testkit::for_each_event_store_rule)
//! into a `match` from rule name to rule. The names the test runner iterates come
//! from the **same** enumeration through a different callback, so a rule dropped
//! from the dispatch table is a red `no such rule` rather than a silent pass.
//!
//! The one thing this harness needs that the shim harness does not is a second
//! isolated store inside one object, because a Durable Object has exactly one
//! database and two rules open two fixture instances at once. Each fixture
//! instance therefore keeps its log under its own
//! [`TableNamespace`](happenstance_cloudflare::TableNamespace), through the
//! adapter's public constructor — the store under test is the store a consumer
//! builds, not a test-only variant of it.
//!
//! # Across a restart
//!
//! A testkit rule runs inside one request, and an object cannot restart itself
//! mid-request. [`restart`] holds rules phased across two requests instead: a
//! before-half writes and returns its evidence as text, the runner restarts the
//! object (an eviction it drives, or a hibernation through `workerd`'s own
//! inactivity timer), and an after-half asserts. Each construction of the object
//! names itself with an [`incarnation::Incarnation`], so an after-half refuses
//! to run across a restart that did not happen. Three wrong stores,
//! [`restart::InstanceLog`], [`restart::FreshHighWater`] and
//! [`restart::MintsPerOpen`], fail exactly the rules the registry lists for
//! them, and only when the restart happens.
//!
//! [`idle`] asks the converse: that an idle object holding the adapter, with or
//! without a partly read stream, keeps nothing pending, so `workerd`'s
//! inactivity timer evicts it. [`idle::IdleHold`] parks the store and the
//! stream inside one future the object owns and polls by hand, and the runner
//! compares the instance that armed it with the one that answers later.
//!
//! [`remint`] runs `CloudflareEventStore::remint_identity` across a real
//! bookmark restore (`onNextSessionRestoreBookmark`), on a deployed object
//! only, because local `workerd` does not implement a restore. Beside it runs
//! the control that skips the re-mint, where an `EventId` must be reissued.
//!
//! [`ingest`] runs the other port, `happenstance-sync`'s ingest family, in the
//! same object (#108 part E3): every ingest rule against
//! `CloudflareIngestStore`, built by the published
//! `namespaced_from_object_state` over the object's own `DurableObjectState`,
//! so each call is one real `ctx.storage.transactionSync`. Beside the family it
//! holds a census of F's D7 failure classes, each judged by an identical retry
//! on the same object, and one attempt of the ingest ceiling, which the runner
//! bisects.
//!
//! [`write_group`] runs the write-group family (#420, SY-39) on the same
//! ingest fixtures: the store reads its log back in the writes that made it,
//! through the columns its own `migrate` adds on this runtime.
//!
//! [`sync_peer`] runs the sync family (#130) against the object as a remote
//! peer: each rule's client sends real requests to the handler the object
//! mounts at `/sync/pull` and `/sync/push`, which serves them through
//! `happenstance_cloudflare::sync_http`. The same routes, reached over a real
//! socket by a native SQLite store, are `tests/sqlite_round_trip.rs`'s
//! subject; `/sync-reset` empties the object between them, as a restore to
//! nothing would.
//!
//! [`sync_mount`] declares the limits of the object's second mount,
//! `/sync-wide/pull` and `/sync-wide/push`, over the same log: wide enough
//! that a push can carry more than Cloudflare's tags-per-call ceiling, which
//! no push under `/sync/`'s `PeerLimits::minimum` can (VT-36).
//!
//! [`append_in_transaction`] appends inside the caller's own `transactionSync`
//! and then fails it (#555): the events must be gone and the store usable. The
//! rule also runs over a wrong bridge, which it rejects.
//!
//! The `/backup/...` routes, in `object::backing_up`, export one object's log
//! to backup files and restore them into another (#557).
//!
//! [`projection`] runs the projection family (#453) against
//! `CloudflareProjectionStore`, and cases of its own beside it, such as a commit
//! nested inside the caller's transaction, a wrong number of values, and a
//! checkpoint read back by a new instance.
//!
//! [`probe`] is the other half of the job: the platform's SQLite walls, measured
//! on the runtime that imposes them (`experiments/durable-object-limits`).
//!
//! [`read_cost`] is what a read and an append guard bill for (#553, #554):
//! rows read, counted by the runtime's own cursors over a log seeded long
//! enough that a cost growing with the square of the log shows.
//!
//! [`soak`] is the adapter half of the week-long run on one deployed object
//! (#559). `soak/README.md` says what the run does and how it is started.
//!
//! # Running it
//!
//! See `harness/workerd/README.md`. The CI job is `workerd` in
//! `.github/workflows/ci.yml`, a sibling of `gate` and never a step inside it.

pub mod append_in_transaction;
pub mod dispatch;
pub mod fixture;
pub mod idle;
pub mod incarnation;
pub mod ingest;
mod object;
pub mod probe;
pub mod projection;
pub mod pull_memory;
pub mod push_memory;
pub mod read_cost;
pub mod remint;
pub mod restart;
pub mod soak;
pub mod sync_mount;
pub mod sync_peer;
pub mod write_group;
