#![cfg_attr(docsrs, feature(doc_cfg))]
// The README's code blocks are compiled as doctests. `cfg(doctest)` keeps the
// prose out of the rendered documentation — it would otherwise appear twice, once
// here and once in the module docs below — while still type-checking every
// example. A README example that does not compile is worse than no example: it is
// the first thing a reader tries, and the first impression the crate makes. (D10)
//
// Only this crate's own README. The repository README lives outside the package
// and `include_str!` would not resolve once this crate is unpacked from its
// artifact — a path that resolves in the working tree and vanishes on publication
// is exactly the failure `cargo package --list` exists to catch, and the list is
// where this include was checked.
//
// The example inside it is `no_run` for the crate's own reason: every `worker`
// binding resolves to a `wasm-bindgen` stub that panics off-target, so an example
// that *ran* on the host would exercise the stub, not a Durable Object. `no_run`
// is the narrowest honest attribute: the block is still compiled and type-checked
// on every `cargo test -p happenstance-cloudflare --doc`, which the claim needs.
#![cfg_attr(doctest, doc = include_str!("../README.md"))]
//! Cloudflare Durable Object adapter for happenstance — the workspace's `!Send`
//! instrument.
//!
//! # Status: bound, implemented, packaged — and released at `0.2.0`
//!
//! This crate depends on [`worker`] and talks to a real Durable Object's
//! `SqlStorage`. [`js`] and [`sql_storage`] are bindings rather than models:
//! `exec` is `worker::SqlStorage::exec`, a cursor is a `SqlStorageCursor`, and
//! a thrown value is a `worker::Error` kept live behind an [`Rc`](std::rc::Rc).
//!
//! Every [`EventStore`](happenstance_core::EventStore) body is real —
//! `migrate`, `append`, `head`, `contains_event_id` and `read` all execute SQL
//! against the object's own storage — and **no unimplemented body remains
//! anywhere in the crate**. The scoped allow of the `clippy::todo` lint that
//! used to stand below the module list left with the last of them, which is
//! what it was written to do; the lint is denied workspace-wide, so the gate
//! now fails on the first one that comes back.
//!
//! There is now something to hang a store off, too. [`host`] stands up one
//! Durable Object's `state` — real SQLite through Node's `node:sqlite`, reached
//! by the same `State::storage().sql()` a `#[durable_object]` class calls — and
//! it is `pub` so that a conformance target, which is a second compilation
//! unit, can name it. It is a **test-and-example surface** and not a second
//! public API: it carries `#[doc(hidden)]`, the adapter stays a library type any
//! real Durable Object class can hold, and [`host`]'s own documentation says
//! what that visibility does and does not promise. Every item in it panics on a
//! real Workers isolate — `process.getBuiltinModule('node:sqlite')` does not
//! exist there — so whether it travels to a consumer at all was left as
//! `publish-ready-crate`'s decision, and hiding it kept that a decision about
//! removing an undocumented item rather than about breaking a published one.
//!
//! **That decision is taken, and it is that the module travels, hidden.** The
//! alternative was to strip it before the crate became publishable, and it
//! fails on reachability rather than on taste: `tests/` is a second compilation
//! unit that links this crate's *public* surface and nothing else, so the
//! conformance target and the fixture contract can only name the host if it is
//! `pub` here. Removing it would take the adapter's only executed conformance
//! run with it. What `#[doc(hidden)]` then buys is that no consumer is *told*
//! about an item that panics where they will run it, and that deleting it later
//! is the removal of an undocumented item rather than a breaking change. The
//! third option — a `test-host` Cargo feature — buys the same thing and costs a
//! `cargo hack` powerset dimension on every run of the gate, so it stays
//! available and unspent.
//!
//! # Status: what publication this crate is ready for, and what it is not
//!
//! Ready to be packaged, and packaged: both licence texts and a README sit
//! beside the manifest inside the package directory, `readme = "README.md"` is
//! stated rather than left to auto-discovery, `publish = false` is gone, and the
//! crate's name is in `PUBLISHABLE` (`xtask/src/package.rs`) — which is the half
//! that matters, because it puts this crate inside the gate step that asserts
//! all three files are in the artifact on every run, forever, rather than
//! leaving it a fact about one working tree. `reconcile` fails in both
//! directions, so the manifest flag and the list cannot drift apart.
//!
//! **Released at `0.2.0`, and that changes what this page owes a reader.** Two
//! commitments arrive with the version and neither is optional now: the
//! `EventStore` clauses marked `[FROZEN]` in the specification are
//! **semver-binding** here as everywhere, and this crate carries the workspace's
//! **MSRV of 1.97.1**, a promise from this release (ADR-0037), bounded by ADR-0067.
//! `ProjectionStore` was not frozen at that release and is since ADR-0063; the
//! `projection-store` feature implements it, and is off by default.
//!
//! Until this release the crates.io name was held by the `0.0.0` placeholder
//! `cargo xtask reserve` generates — a standalone crate sharing nothing with this
//! workspace but its metadata — for the reason `xtask/src/reserve.rs` gives:
//! publishing the real crate at a real version would have made this API
//! semver-binding before the phases that freeze it did so deliberately, against
//! evidence. Those phases have run. The placeholder has done its job and the real
//! crate is what `0.2.0` puts on the registry.
//!
//! # Conformance: what has run, where, and what is deliberately not asked to
//!
//! **The event-store family runs in full, on this target, inside the gate.**
//! `crates/happenstance-cloudflare/tests/durable_object_conformance.rs` is three
//! lines — `happenstance_testkit::event_store_conformance!` with
//! `emit = happenstance_testkit::emit_wasm` and a `CloudflareFixture` — and
//! `cargo xtask ci` executes it on `wasm32-unknown-unknown` under
//! `wasm-bindgen-test-runner`. The rule set is not a claim this file makes: the
//! macro expands `for_each_event_store_rule!`, which is the one place the list
//! is written, and `xtask`'s registry asserts every name that enumeration
//! declares out of the target's own `--list` **before** the run starts. A
//! wasm32-only subset is not a thing anybody here has to be trusted about.
//!
//! ## What it runs *against*, stated precisely
//!
//! A `DurableObjectState`-shaped shim shipped in this crate, backed by Node's
//! own `node:sqlite` — [`host`], and its documentation is the long form. The
//! adapter above it is unmodified: `worker::State::from(…)` →
//! `state.storage().sql()` → `worker::SqlStorage::exec`, with `worker`'s real
//! `wasm-bindgen` externs in the middle and real SQLite underneath. What is
//! doubled is the *runtime*, never the adapter.
//!
//! **It is not `workerd`.** No `wrangler`, no `miniflare`, no
//! `vitest-pool-workers`, no isolate, no eviction, no hibernation and none of
//! the platform's own storage ceilings. Getting a `workerd`-class runner inside
//! `cargo xtask ci` is an escalated blocking finding this project raised rather
//! than absorbed, and it is ADR-0023's to settle. Two things therefore remain
//! provisional and are marked as such where they are stated: the three capacity
//! limits below, and what a real isolate restart would do to an acknowledged
//! write. Everything else — every rule of the enumeration, against a `!Send`
//! store, on `wasm32-unknown-unknown`, in the same terminal scroll as the rest
//! of the gate — genuinely executed.
//!
//! The fixture lives in `tests/support/mod.rs` rather than in `src/`, because
//! `happenstance-testkit` is a dev-dependency and an `impl Fixture` here would
//! put the suite that measures this adapter into the runtime graph of every
//! consumer of it. Its own contract — one instance is one object, two instances
//! share nothing, `connect()` is a second handle onto *that* object — is held
//! honest by `tests/fixture_contract.rs`.
//!
//! ## The concurrency family is not invoked, and that is a reason rather than a
//! ## silence
//!
//! `event_store_concurrency_conformance!` binds `F::Store: EventStore + Send`
//! and its module is `#[cfg(not(target_arch = "wasm32"))]`, because the family
//! needs threads to spawn. This adapter's store is `!Send` by construction — it
//! is the *reason* the bare flavour exists — and `wasm32-unknown-unknown` has no
//! threads, so a `!Send` adapter **cannot** invoke that family and is not
//! expected to.
//!
//! Read that as a narrowing of the word *conformant* and nothing more. It costs
//! this adapter nothing it could otherwise have had: a Durable Object is a
//! single-threaded actor with exclusive ownership of its storage, so there is no
//! second writer for a race to elect a winner between, and the interleaving the
//! family exists to stress is not reachable here at all. What the event-store
//! family *does* run against this store includes
//! `interleaved_appends_on_one_handle_elect_one_winner` and
//! `a_live_read_stream_does_not_block_an_append`, which are the single-threaded
//! shapes of the same question.
//!
//! ## The capacity limits this store declares
//!
//! VT-21 asks a store to document its actual limit. What follows is **this
//! adapter's declared refusal policy, not a measured physical wall** — the
//! paragraph under the table says exactly what was and was not observed, and
//! it is the first thing to read here rather than the last. The numbers are
//! enforced by [`event_store::CloudflareEventStore`]'s own ceiling check
//! **before any SQL is issued**, which is what lets a refusal name *which*
//! ceiling was crossed — a refusal classified after the fact from a thrown
//! storage error could not, and a refusal arriving after some rows had landed
//! would be a partial batch.
//!
//! | Limit | Value | Refused as |
//! | --- | --- | --- |
//! | payload (`data`) | 1,048,576 bytes (1 MiB) | `AppendError::ExceedsStoreLimit { limit: StoreLimit::EventDataLen, .. }` |
//! | tags per event | 1,024 | `… limit: StoreLimit::TagsPerEvent` |
//! | events per append | 1,024 | `… limit: StoreLimit::EventsPerBatch` |
//! | `metadata` per event | 524,288 bytes (512 KiB) | `… limit: StoreLimit::MetadataLen` |
//! | tags per call, summed over its events | 262,144 | `… limit: StoreLimit::TagsPerBatch` |
//!
//! The first three clear their guaranteed minimum by a wide margin — sixteen,
//! sixteen and eight times — the metadata ceiling has none to clear
//! (ADR-0043), and the tags-per-call ceiling clears its own 32 times. The first
//! four are each a **stated** ceiling, not the physical maximum: **no
//! physical wall was observable on the executing host** at 8 MiB of payload,
//! 16,384 tags or 8,192 consecutive inserts, and that host is a Node process
//! rather than `workerd`, so it does not enforce the platform's documented caps.
//! They are this adapter's **own refusal policy**, carved from Cloudflare's
//! documented row limit of 2 MB, read as 2,000,000 bytes; one row at all four
//! ceilings is 1,835,264 bytes and fits (ADR-0093). The experiment's
//! README records the failure to locate the wall as its central finding.
//!
//! The fifth **is** placed against a wall a deployed object hit: one call of
//! 512 events of 1,024 tags ran past the object's storage timeout and reset
//! it (#371), and 262,144 is half that (ADR-0100). `ingest`
//! counts every foreign event and every compensation toward it.
//!
//! What *was* measured, on this host and reproducibly: the declared value is
//! accepted and read back byte-for-byte, and one more is refused as
//! `ExceedsStoreLimit` naming the ceiling it crossed. That is exactly what CF-40
//! asks a store to guarantee — it does not ask for the largest value the store
//! could ever take, and an unstable exact maximum is how a green run becomes a
//! flaky one. Locating the real wall needs a `workerd`-class runner, which is
//! the escalated blocking finding ADR-0023 owns. The derivations and the two
//! consecutive identical runs behind them are in
//! `experiments/durable-object-limits/README.md`.
//!
//! ## The query widths this store does *not* refuse
//!
//! A separate table on purpose, because it answers a different question. Every
//! row above is a value the store **refuses**, and names the `StoreLimit` it
//! refuses with. What follows is the opposite: a query wider than either number
//! is **chunked and merged, never refused**, because a `Query` bounds nothing by
//! design — VT-23 requires every store to evaluate at least 128 items and puts
//! no ceiling above that — and a query-item refusal is not an append outcome, so
//! the contract has no variant to report one through.
//!
//! | Width | Value | What it is |
//! | --- | --- | --- |
//! | [`MAX_QUERY_ARMS_PER_STATEMENT`](event_store::CloudflareEventStore::MAX_QUERY_ARMS_PER_STATEMENT) | 5 | index arms in one statement: `workerd`'s compound-`SELECT` wall of 5 terms, exactly |
//! | [`MAX_QUERY_PARAMETERS_PER_STATEMENT`](event_store::CloudflareEventStore::MAX_QUERY_PARAMETERS_PER_STATEMENT) | 90 | bound parameters in one statement's arms: `workerd`'s wall of 100, less the one parameter around them and headroom |
//!
//! **They are published because VT-23 does not ask for them.** Unlike VT-21,
//! VT-22 and VT-24, VT-23 imposes no documentation obligation — a store *may*
//! refuse a wider query and need not say where. That silence is exactly how two
//! adapters shipped under one contract at one version can have materially
//! different query capability with nothing on either page to compare. These
//! numbers are **not** `happenstance-sqlite`'s 400 and 30,000, and need not be:
//! they are `workerd`'s walls, measured inside it (ADR-0079), where the sibling's
//! are SQLite's compiled defaults. An item binds at most 8 parameters whatever its
//! width, so a 128-item query is 26 statements here and one there; both answer it.
//!
//! [`planned_statement_count`](event_store::CloudflareEventStore::planned_statement_count)
//! is how a caller asks before deploying rather than after. It counts asking the
//! query once; a read page asks again when an item must search for its rows.
//!
//! What does differ is the **merge**, and it differs for this runtime's reason.
//! A Durable Object is a single isolate with a real memory ceiling, so the read
//! path here sorts and truncates after every statement of a page rather than
//! after all of them — one page plus one chunk resident, however wide the query
//! — which is exact rather than approximate. `src/query_sql.rs` carries the
//! argument.
//!
//! ## The model family is not in the graph on this target
//!
//! It sits behind the testkit's off-by-default `proptest` feature, and both
//! `fixtures::strategies` and `model` carry a target condition on top of that
//! feature — because a Cargo feature is **not** target-scoped, so
//! `--all-features` would otherwise switch it on for `wasm32`, where `proptest`
//! is not a dependency at all. So it is absent here by construction rather than
//! by choice, and there is nothing for this adapter to opt into.
//!
//! # After a point-in-time restore
//!
//! A Durable Object rolled back to a bookmark rolls back this store's events, the
//! row holding its `StoreId` and the counter that hands out positions, all
//! together. The restored object would then hand out `EventId`s it already gave
//! to events written after the bookmark, and a replication peer would drop the
//! new events as duplicates. So before the restored object accepts its first
//! append, the deployment calls
//! [`CloudflareEventStore::remint_identity`](event_store::CloudflareEventStore::remint_identity)
//! on every log in it.
//!
//! The store cannot do this itself: the platform sends a restored object no
//! signal, and anything the store could write to remember is rolled back with
//! it. VT-6 permits mint-once only because this procedure is documented, which
//! the README's *After a point-in-time restore* section does in full.
//!
//! # What this crate is for
//!
//! It implements the **bare** [`EventStore`](happenstance_core::EventStore)
//! rather than the derived `SendEventStore` — `happenstance-neon` does too, and
//! for its own reason — and it is the only one whose `Error` is genuinely
//! `!Send`. That second conjunct is the load-bearing one, and it is what the
//! ES-6 verdict below actually rests on. That
//! makes it the sole instrument for ES-6 — "whether `Error` gains `Send +
//! Sync`" — which the specification settles precisely because the two other
//! in-tree confirmations are free by construction: `MemoryStoreError` is
//! uninhabited and `SqliteEventStoreError` has one placeholder variant, so
//! neither could fail the bound if the bound were wrong.
//!
//! # Findings
//!
//! Made against a stand-in, and each one now either **confirmed** against the
//! real API or corrected in place with the correction stated. A finding quietly
//! deleted is a finding that will be re-discovered.
//!
//! ## 1. A real `JsValue` is `Send + Sync` — and so is `worker`'s own storage
//!
//! `wasm-bindgen` 0.2.131, `src/lib.rs:200-208`:
//!
//! ```text
//! pub struct JsValue {
//!     idx: u32,
//!     _marker: PhantomData<*mut u8>, // not at all threadsafe
//! }
//!
//! #[cfg(not(target_feature = "atomics"))]
//! unsafe impl Send for JsValue {}
//! #[cfg(not(target_feature = "atomics"))]
//! unsafe impl Sync for JsValue {}
//! ```
//!
//! **Confirmed, and it is worse than the stand-in recorded.** Workers builds
//! `wasm32-unknown-unknown` without `atomics`, so `JsValue` — and therefore
//! `worker::Error`, including its `Internal(JsValue)` and `UnknownJsError {
//! original: JsValue, .. }` variants — is `Send + Sync` there; and the host
//! build, where `target_feature = "atomics"` is likewise unset, gets the same
//! two impls. `worker` then writes two more of its own, on the storage handle
//! and on its cursor (`worker-0.10.0/src/sql.rs`). Four `unsafe impl`s in the
//! dependency graph, all of which this crate would inherit by holding one of
//! those types bare. The specification's premise for ES-6, that "an adapter
//! error holding a `JsValue` or an `Rc<str>` satisfies [the unbounded type] so
//! a spawned handler's error cannot cross a `JoinHandle`", is half wrong: the
//! `JsValue` half costs nothing, the `Rc` half costs everything.
//!
//! That is why every JS-side value in this crate is reached through an `Rc` —
//! [`js::JsHandle`] holds `Rc<JsValue>`, [`js::JsThrow`] holds
//! `Rc<worker::Error>`, [`sql_storage::SqlStorage`] holds
//! `Rc<worker::SqlStorage>`. `Rc<T>` is `!Send` for **every** `T`, including a
//! `T` that carries an `unsafe impl Send`. The thrown value stays live; the
//! auto trait does not come with it. It is also not an option to mimic the
//! hatch: this workspace sets `unsafe_code = "forbid"`, so an adapter
//! can only ever *inherit* that escape hatch, never write it.
//!
//! ## 2. Stringifying a thrown value loses a capability, not information the
//!    caller needs
//!
//! [`js::JsThrow`] keeps the thrown value and can call
//! [`js::JsHandle::property`]; `StringifiedThrow` keeps `String(value)` and
//! cannot. On the one question the port makes a caller ask — was this a
//! conflict? — they answer identically, because a Durable Object surfaces
//! SQLite's own text (`UNIQUE constraint failed: event.position`) through the
//! thrown `Error`'s `message` and exposes no numeric code. **Confirmed against
//! the real API**: `worker` caches `name`, `message` and `code` at conversion
//! and finds no SQLite code to cache, which is why
//! [`js::JsThrow::is_constraint_violation`] probes `code` and then falls
//! through to the message every time. The capability that is genuinely lost is
//! *forward* compatibility: a caller holding the live value can read a field
//! nobody has thought of yet.
//!
//! **`StringifiedThrow` is `pub(crate)` and is deliberately not linked above.**
//! Read the paragraph as the comparison it is — the two shapes ES-6 had to
//! choose between — and not as an invitation, because the route it describes is
//! one this crate has withdrawn. The finding is unchanged by the withdrawal: it
//! is about what stringifying *costs*, which is a fact about the two shapes and
//! not about which of them a caller can name. Keeping the name in prose while
//! removing the link is the whole of the edit, and it is the point — a page that
//! argues for a route the API no longer offers is worse than one that never
//! mentioned it. `js.rs` carries why the type stayed and why it stopped being
//! public.
//!
//! **Now observed rather than predicted, and from the caller's seat rather than
//! this module's.** The `es6_reconstruction` tests in this file drive a
//! constructed thrown value through `worker`'s real bindings, this crate's real
//! classifier and
//! [`EventStore::append`](happenstance_core::EventStore::append), and rebuild
//! the one fact a caller must branch on — conflict versus transport fault — out
//! of the public surface alone. They carry their own positive control, so they
//! are assertions that can fail rather than assertions that cannot.
//!
//! ## 3. The conflict signal never travels in `Self::Error` anyway
//!
//! `happenstance-core` lifts the DCB concurrency signal out of the adapter's
//! error type and into
//! [`AppendError::ConditionViolated`](happenstance_core::AppendError::ConditionViolated).
//! So the adapter has to classify the constraint violation *before* `Self::Error`
//! is constructed, whatever `Self::Error` is. Note the absence of a
//! `ConditionViolated` variant on
//! [`event_store::CloudflareEventStoreError`] — that is the finding made
//! structural. Stringification therefore cannot cost the caller the conflict
//! signal, because the conflict signal is not in the error type on any adapter.
//!
//! What the error type *does* owe a caller is the other half of the same
//! branch: enough to tell a transport fault from a conflict, from a capacity
//! refusal, from a binding nobody wired up. A classifier that picks the right
//! `AppendError` arm and then discards the evidence satisfies every other check
//! in this repository and leaves that caller with nothing to act on;
//! the `es6_reconstruction` tests name that shape and reject it.
//!
//! ## 4. The `Send` flavour does not imply a `Send` error either
//!
//! `SendStoreWithLocalError`, in this crate's `src/send_shape.rs`, implements
//! `SendEventStore` — `Send` store, `Send` stream, `Send` future — with a
//! `!Send` `Error`, and compiles. So ES-6's named rule
//! `store_error_crosses_a_join_handle` is bound by ADR-0009's marker, not the
//! port, for *every* adapter (ADR-0114). See that file for the probe and
//! for the `compile_fail` half that pins the marker against this store.
//!
//! # The ES-6 verdict
//!
//! **Recorded here; minted elsewhere.** On the four findings above, ADR-0009's
//! decision holds and this adapter is the evidence for it rather than the
//! exception to it: a caller recovers conflict-versus-transport from what
//! `append` hands back *without* `Error` carrying a `Send + Sync` bound, so the
//! strength belongs in a downstream marker rather than in the port. Both halves
//! of the clause now have an artefact in this file — the auto-trait half in the
//! `!Send` probes, the information half in `es6_reconstruction` — and a reader
//! asking what ES-6 resolved to finds both without leaving the page.
//!
//! The decision atom that states it, with the alternatives that lost, is
//! `adr-0023-and-atom-resolutions`', authored through `/redkiln:kb-ingest`.
//! Nothing under `.kb/` is written by this crate, and
//! `.kb/decisions/0009-error-send-sync.md` is accepted and immutable.
//!
//! # Capability limits that are not type errors
//!
//! Two, and neither shows up as an `error[E….]`:
//!
//! * **A cursor is not a stable snapshot — and it did not have to be.**
//!   Cloudflare documents that a `SqlStorageCursor` held across an `await`
//!   "does not provide a stable snapshot of query results", and this crate used
//!   to record that as an unresolved choice between laziness and isolation,
//!   citing ES-9. **Both halves of that were wrong, and the correction is the
//!   finding.** ES-9 is `from` *names a position, not an index*; the clauses
//!   that carry the sample obligation are **ES-11** (a read is one sample) and
//!   **ES-12** (all items of one query share it), and ES-11 states outright
//!   that "laziness is therefore permitted and never required". So there was no
//!   dilemma to resolve, only a mechanism to implement: ADR-0011's
//!   ceiling-and-page, which [`event_store::SqlRowStream`] uses. A position
//!   ceiling is captured no later than the first poll, every statement after
//!   the first is bounded by it, and each page is drained into memory before
//!   the caller can suspend — so no cursor ever spans a suspension point and
//!   the collision does not arise. [`sql_storage::SqlError::CursorInvalidated`]
//!   remains as the report for a cursor that *is* outlived by another
//!   statement, which is now only reachable by a caller driving `exec`
//!   directly. ES-11 and ES-12 name **this adapter** as the falsifier they were
//!   most at risk from; the ceiling is affordable here, so it does not bite,
//!   and what it costs is one extra statement per page and the rows those pages
//!   re-read.
//! * **A caught throw does not roll back the turn.** A Durable Object's
//!   implicit transaction commits when the handler returns *normally*, and this
//!   adapter converts every throw into an `Err(…)` and returns normally —
//!   which is what a caller branching on `AppendError` needs it to do, and
//!   which means the rows a failed batch had already written would commit with
//!   the rest of the turn. Isolation is not atomicity, and reading the first as
//!   the second was this crate's own error for one milestone. `SAVEPOINT` is
//!   not available either: a Durable Object rejects transaction control through
//!   `sql.exec()`. So all-or-none is *done*, explicitly, by
//!   [`event_store::CloudflareEventStore`]'s write path discarding the
//!   positions a failed batch was assigned — exact rather than best-effort,
//!   because nothing is awaited mid-batch. When the discard itself fails, the
//!   caller is told through
//!   [`event_store::CloudflareEventStoreError::PartialBatch`] — and a retry is
//!   still safe after it: the rows left behind never reached the `UPDATE` that
//!   stamps a batch into events, so no read, `head` or append guard sees them.
//! * **Positions are bounded by 2^53, not 2^64.** Workers SQL widens integers
//!   through a JS number on the way out, so a `SequencePosition` above
//!   `Number.MAX_SAFE_INTEGER` is not round-trippable even though
//!   `NonZeroU64` permits it. A stored value that crossed the line arrives back
//!   as [`sql_storage::SqlValue::Real`] rather than as a narrowed integer, and
//!   is reported as
//!   [`event_store::CloudflareEventStoreError::StoredPosition`].
//!
//! **What a dropped `append` future does** is ES-23's question, and it is
//! answered in [`event_store`]'s own `# Cancellation` section — beside the
//! body it is about.
//!
//! # Targets
//!
//! `wasm32-unknown-unknown` is the target this crate exists for and the only
//! one where its bindings resolve to a live JavaScript heap. It also compiles
//! on the host. The host build is a convenience rather than evidence: nothing
//! outside this crate's tests is `cfg`-gated, so it says only that the crate is
//! portable, not that a Durable Object adapter is — every `worker` binding it
//! links resolves to a stub that panics rather than to a JavaScript heap.
//!
//! What the host build *is* good for is the one thing a contributor needs in
//! their inner loop: the `!Send` probes below run there, under an ordinary
//! `cargo test`, with no wasm toolchain at all. They run on `wasm32` too — see
//! the twin below for why one target is not enough.
//!
//! # Running this crate's tests
//!
//! **Two commands, and neither alone reaches everything.** The wasm32 one:
//!
//! ```console
//! $ CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
//!     cargo test -p happenstance-cloudflare --all-features --target wasm32-unknown-unknown \
//!       --lib --test durable_object_conformance --test fixture_contract \
//!       --test wf11_memory_ceiling --test wide_query_ceiling
//! ```
//!
//! `--lib` alone reaches only the cases in `src/`: the conformance suite is the
//! `durable_object_conformance` target under `tests/`. The list is the one
//! `xtask`'s `WASM_TARGETS` and `WASM_UNIT_TARGETS` rows carry for this package.
//!
//! The host one is a plain `cargo test -p happenstance-cloudflare`: the query
//! planner, namespaces, `!Send` probes and host-only targets, never a store that
//! appends or reads. **That is a property of the store, not a choice.** Every `worker`
//! binding links on the host and resolves to a `wasm-bindgen` stub that panics
//! when called, so a `SqlStorage` cannot be *driven* off-target at all: the
//! tests that append and read have to be where a JavaScript heap is. What moved
//! with them is only what had to; the probes stayed host-reachable and gained a
//! target-side twin rather than being relocated.
//!
//! Two things the command needs, and both fail confusingly if they are missing:
//!
//! * **`wasm-bindgen-test-runner`, matching `Cargo.lock`'s `wasm-bindgen`
//!   exactly** — the runner refuses a mismatched schema part way through a test
//!   binary. `cargo install wasm-bindgen-cli --version <locked> --locked`.
//! * **Node 24.** The runner's host is Node, and `host.rs`'s Durable Object
//!   shim opens Node's own `node:sqlite` — real SQLite, the engine a Durable
//!   Object runs — with `workerd`'s statement limits, an option Node 22 lacks.
//!   On an older Node every case fails at once inside the shim, which reads as
//!   "the adapter is broken" and is not.
//!
//! Neither is a precondition for touching the crate: `cargo test`,
//! `cargo clippy` and `cargo check` all run on a stock stable toolchain with no
//! wasm target installed. The gate runs the command above for you, a target
//! at a time — those rows are what the `wasm32 run of the conformance rules`
//! step executes — so a regression here fails the gate
//! rather than waiting for someone to think of running it.

#![doc(html_no_source, /* one line: rustfmt keeps a commented list whole, and the lines below are cited by number */ html_logo_url = "https://raw.githubusercontent.com/Wet-Ink-Corporation/happenstance/main/assets/brand/favicon.svg", html_favicon_url = "https://raw.githubusercontent.com/Wet-Ink-Corporation/happenstance/main/assets/brand/favicon.svg")]

pub mod event_store;
// The Durable Object host. `pub`, and the visibility is the decision rather
// than the placement.
//
// It used to be `#[cfg(all(test, target_arch = "wasm32"))] mod test_object`,
// which was right while its only callers were this crate's own `#[cfg(test)]`
// modules and wrong the moment a conformance target needed it. An integration
// test is a **second compilation unit**: it links this crate's public surface
// and nothing else, so a `#[cfg(test)]` module in `src/` is not merely
// inconvenient from `tests/` — it does not exist there. That is the one closed
// question about the host's placement, and it is why this line is `pub`.
//
// What the visibility does *not* buy is a second public API. The adapter stays
// a library type any `#[durable_object]` class can hold, this module reaches it
// through the same `CloudflareEventStore::new(sql)` a production class calls,
// and the crate documentation above says so. `publish = false` is now gone, and
// the decision that removal forced has been taken: the module travels, hidden.
// It has to be `pub` for `tests/` to name it at all, and it is a smaller
// decision for the module being one item rather than a `cfg` maze — the crate
// documentation above carries the argument and the alternative that lost.
//
// `#[doc(hidden)]`, and the attribute is doing real work rather than tidying the
// docs. `pub` is a **semver promise** as well as a reachability decision, and
// every item behind this one — the host, `durable_object`, both arming helpers,
// `statements` — panics on a real Workers isolate, because
// `process.getBuiltinModule('node:sqlite')` does not exist there. Shipping them
// as documented public API would promise a consumer something that cannot work
// where they will run it, and would make `publish-ready-crate`'s question
// "should this travel at all?" a *breaking change* rather than the removal of an
// undocumented item: ADR-0066 §5 leaves hidden items out of the 1.0 promise. A
// `test-host` Cargo feature buys the same and costs a `cargo hack` dimension.
#[doc(hidden)]
pub mod host;
pub mod js;
mod namespace;
mod query_sql;
#[doc(hidden)] // `pub` for its own doctests alone, and hidden for `host`'s reason (#578)
pub mod send_shape;
pub mod sql_storage;

pub use event_store::{CloudflareEventStore, CloudflareEventStoreError, SqlRowStream};
// `StringifiedThrow` was here and is `pub(crate)` now. The re-export and the
// visibility are one decision, and the compiler is what keeps them one: a
// `pub use` of a crate-private item is `error[E0365]`, so this line could not
// have been left behind by accident. What could be left behind is the *reason*,
// which is on the type's own page in `js.rs`, and the crate root's Finding 2,
// which argued for a route this crate has now withdrawn and was edited with it.
pub use js::{JsHandle, JsThrow};
pub use namespace::{InvalidTableNamespace, TableNamespace};
pub use sql_storage::{SqlCursor, SqlError, SqlRow, SqlStorage, SqlValue};

/// Compiled proof that `StringifiedThrow` cannot be named from outside this
/// crate, and that the module it lives in still can.
///
/// **This replaces four doctests rather than adding a fifth.** Two proved the
/// struct literal unbuildable downstream and two that the field could not be
/// assigned on a value already held; both facts survive and both are subsumed,
/// because a caller who cannot name the type cannot reach either seal. What is
/// worth proving after the narrowing is the narrowing.
///
/// **Why the type is `pub(crate)`.** Both of its in-crate roles — the recorded
/// alternative to [`JsThrow`], and `the_probe_is_not_vacuous`'s positive
/// control — are satisfied by a private type, and nothing in the workspace ever
/// consumed it as a caller would. The evidence for a public audience does not
/// exist rather than being outweighed: this crate held only a `0.0.0`
/// placeholder on the registry, which is not a predecessor because nothing was
/// ever under it, so `0.2.0` was the one release at which withdrawing a name
/// cost nobody anything. After it the same change is a major version.
///
/// **Rejects:** restoring `pub struct StringifiedThrow`. The first block then
/// compiles and the test fails with *"Test compiled successfully, but it's
/// marked `compile_fail`"*. The block names the type through its module path
/// rather than through the re-export above, deliberately — that is the path a
/// consumer reaches for once a re-export is gone, and it is the one the `pub`
/// on the type controls.
///
/// **The other half needs no test, because the compiler will not let the two
/// disagree.** A `pub use` of a `pub(crate)` item is `error[E0365]`, so putting
/// the name back into the re-export above without also restoring the `pub`
/// fails to build this crate at all. The two edits cannot drift apart, which is
/// why there is one doctest here and not two.
///
/// Checked against the compiler rather than asserted: compiled as an ordinary
/// integration test, the block is `error[E0603]: struct `StringifiedThrow` is
/// private` and nothing else — the only error, reported once per mention.
///
/// ```compile_fail
/// fn seen(t: happenstance_cloudflare::js::StringifiedThrow)
///     -> happenstance_cloudflare::js::StringifiedThrow { t }
/// # fn main() {}
/// ```
///
/// The **twin** must compile, and it differs by one identifier. Bare
/// `compile_fail` passes when a snippet fails for *any* reason — a typo in the
/// crate name, a module that moved, a `js` that stopped being `pub` would all
/// report ok against a false claim — and the error-code spelling is the weaker
/// check rather than the stricter one, because rustdoc on 1.97.1 silently
/// ignores an annotation it cannot match. The measurement behind that is
/// recorded in `happenstance-testkit`'s `contract.rs`, and this crate's own
/// `js.rs` already relied on it.
///
/// ```
/// fn seen(t: happenstance_cloudflare::js::JsThrow)
///     -> happenstance_cloudflare::js::JsThrow { t }
/// # fn main() {}
/// ```
#[cfg(doctest)]
pub mod stringified_throw_is_crate_private {}

/// The two crates whose types this adapter's own signatures name, re-exported so
/// a caller cannot end up holding a second, identically-printing copy of either.
/// `reexported_paths` at the foot of this file states what that does and does not buy.
pub use {happenstance_core, worker};

/// Compiled proof that the types this crate exists for are `!Send`.
///
/// Autoref specialisation, the only way to observe the *absence* of an auto
/// trait on stable: method resolution tries inherent candidates before trait
/// ones and discards an inherent candidate whose bounds do not hold, so
/// `is_send()` resolves to the inherent method when `T: Send` and falls through
/// to the trait method when it does not. A compile-time decision, reported as a
/// runtime `bool`.
///
/// Lifted from `happenstance-testkit/tests/local_conformance.rs:266-289`, which
/// is where the workspace first needed it.
///
/// **No longer gated off `wasm32`.** It used to be, on the argument that "a
/// dev-dependency that only exists to run four assertions is a dev-dependency
/// `cargo deny` has to clear on every run". That argument inverted the moment
/// `worker` landed: `wasm-bindgen-test` is a target-scoped dev-dependency this
/// crate needs anyway, and — decisively — the auto-trait leak these assertions
/// exist to catch is written `#[cfg(not(target_feature = "atomics"))]`, so it
/// can only be observed on the target it is compiled for. A host-only probe
/// would have been a detector pointing away from the thing it detects.
#[cfg(test)]
mod not_send_probe {
    use core::marker::PhantomData;

    pub(crate) struct Probe<T>(pub(crate) PhantomData<T>);

    pub(crate) trait NotSend {
        fn is_send(&self) -> bool {
            false
        }
    }

    impl<T> NotSend for Probe<T> {}

    impl<T: Send> Probe<T> {
        // `&self` is the entire mechanism: an associated function is resolved by
        // path and would never fall through to the trait candidate.
        #[allow(clippy::unused_self)]
        pub(crate) fn is_send(&self) -> bool {
            true
        }
    }
}

/// The four assertions, written once and run on both targets.
///
/// A twin is only worth having if it fails for the same reasons, so the two
/// test modules below are wrappers over these four functions rather than two
/// copies of them. The names are the test names, so a failure names the same
/// fact wherever it happens.
#[cfg(test)]
mod not_send_assertions {
    use core::marker::PhantomData;

    use super::not_send_probe::{NotSend as _, Probe};
    use super::{CloudflareEventStore, CloudflareEventStoreError, JsHandle, SqlRowStream};
    use crate::js::StringifiedThrow;
    use crate::send_shape::send_flavour::{SendStoreWithLocalError, SendStreamWithLocalError};

    macro_rules! assert_not_send {
        ($type:ty, $why:literal) => {
            assert!(
                !Probe::<$type>(PhantomData).is_send(),
                concat!(stringify!($type), " must be !Send: ", $why)
            );
        };
    }

    macro_rules! assert_send {
        ($type:ty, $why:literal) => {
            assert!(
                Probe::<$type>(PhantomData).is_send(),
                concat!(stringify!($type), " must be Send: ", $why)
            );
        };
    }

    /// Without a positive control this whole module would also pass if the probe
    /// were simply broken and always answered `false` — which is exactly the
    /// vacuity ES-6 exists to remove.
    pub(crate) fn the_probe_is_not_vacuous() {
        assert_send!(
            happenstance_core::SequencePosition,
            "it is a NonZeroU64 and the probe is meant to say so"
        );
        assert_send!(
            StringifiedThrow,
            "it holds a String, which is the entire point of the stringified shape"
        );
        assert_send!(
            worker::SqlStorage,
            "worker writes `unsafe impl Send` on it, which is the hatch this crate must not inherit"
        );
    }

    pub(crate) fn the_js_boundary_types_are_not_send() {
        assert_not_send!(
            JsHandle,
            "it holds an Rc<JsValue>, and Rc is what removes Send from a value that has it"
        );
        assert_not_send!(
            CloudflareEventStore,
            "a Durable Object is a single-threaded actor reached through a JS handle"
        );
        assert_not_send!(
            SqlRowStream,
            "a live cursor cannot leave the object's thread"
        );
    }

    /// ES-6, stated as an assertion. This is the only error type in the
    /// workspace that can fail a `Send + Sync` bound on `EventStore::Error`.
    pub(crate) fn the_error_type_is_not_send() {
        assert_not_send!(
            CloudflareEventStoreError,
            "ES-6 is undecidable against error types that are Send by construction"
        );
    }

    /// Finding 4: the derived flavour's obligations are all satisfied and the
    /// error is still `!Send`.
    pub(crate) fn the_send_flavour_does_not_imply_a_send_error() {
        assert_send!(SendStoreWithLocalError, "the trait has a Send supertrait");
        assert_send!(
            SendStreamWithLocalError,
            "SendEventStore::read must return a Send stream"
        );
        assert_not_send!(
            <SendStoreWithLocalError as happenstance_core::SendEventStore>::Error,
            "and yet the error it yields cannot cross a thread"
        );
    }
}

/// The host half, reachable by a plain `cargo test -p happenstance-cloudflare`
/// with no wasm toolchain installed at all.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::not_send_assertions as probe;

    #[test]
    fn the_probe_is_not_vacuous() {
        probe::the_probe_is_not_vacuous();
    }

    #[test]
    fn the_js_boundary_types_are_not_send() {
        probe::the_js_boundary_types_are_not_send();
    }

    #[test]
    fn the_error_type_is_not_send() {
        probe::the_error_type_is_not_send();
    }

    #[test]
    fn the_send_flavour_does_not_imply_a_send_error() {
        probe::the_send_flavour_does_not_imply_a_send_error();
    }
}

/// The target half — the twin, and the reason a host-only probe was not enough.
///
/// `unsafe impl Send for JsValue` is written `#[cfg(not(target_feature =
/// "atomics"))]`, so whether this crate's types are `Send` is a question with
/// two answers until both targets are asked. The positive control travels with
/// the twin: a control that only runs on the host proves nothing about a probe
/// compiled for another target.
#[cfg(all(test, target_arch = "wasm32"))]
mod wasm_tests {
    use wasm_bindgen_test::wasm_bindgen_test;

    use super::not_send_assertions as probe;

    #[wasm_bindgen_test]
    fn the_probe_is_not_vacuous() {
        probe::the_probe_is_not_vacuous();
    }

    #[wasm_bindgen_test]
    fn the_js_boundary_types_are_not_send() {
        probe::the_js_boundary_types_are_not_send();
    }

    #[wasm_bindgen_test]
    fn the_error_type_is_not_send() {
        probe::the_error_type_is_not_send();
    }

    #[wasm_bindgen_test]
    fn the_send_flavour_does_not_imply_a_send_error() {
        probe::the_send_flavour_does_not_imply_a_send_error();
    }
}

/// ES-6's **other** half: not "can the error cross a thread", but "does the
/// error still say anything a caller can act on".
///
/// The auto-trait half lives above and is a fact about types. This module is a
/// fact about *contents*, and it is deliberately in the same file: a reader who
/// comes to this crate asking what ES-6 resolved to should find both answers
/// without leaving the page.
///
/// # What a caller is actually deciding
///
/// Someone holding an [`AppendError`](happenstance_core::AppendError) at the
/// edge of their own handler has exactly one branch to take, and the two arms
/// are expensive in opposite directions:
///
/// * **A conflict** — another writer got there first. Retrying the same batch
///   is wrong; the decision model has to be re-read and rebuilt.
/// * **A transport fault** — the store failed for a reason that has nothing to
///   do with the caller's condition. Rebuilding the decision model is wasted
///   work; the right move is to retry.
///
/// Getting that backwards costs either a livelock against a condition that will
/// never pass, or a silently dropped command. So the question this module asks
/// is whether a caller can *recover* the distinction from what `append` hands
/// back — reading only what a downstream crate could read.
///
/// # Why this cannot be a conformance rule
///
/// Every event-store rule asserts on the success path or on a store-produced
/// `AppendError`, and none reads an adapter error's *contents* — a portable rule
/// could not, without asserting on some particular adapter's internals. The
/// portable neighbour is already covered elsewhere:
/// `ViolationAsStoreErrorStore` in the testkit's mutation coverage rejects a
/// violation reported on the wrong `AppendError` arm, for every adapter. What is
/// left is unportable by construction, which is exactly why the workspace's only
/// `!Send` adapter is the only instrument for the clause.
///
/// # Why the tier is `wasm32`
///
/// `worker`'s bindings resolve to panicking stubs off the target, so a store
/// cannot be *driven* on the host at all — only the type-level probes above can
/// run there, and they do. Everything here needs a live JS heap.
#[cfg(all(test, target_arch = "wasm32"))]
mod es6_reconstruction {
    use happenstance_core::{AppendCondition, AppendError, Event, EventStore, Query, QueryItem};
    use wasm_bindgen_test::wasm_bindgen_test;

    use super::event_store::{CloudflareEventStore, CloudflareEventStoreError};
    use crate::host::{arm_throw, durable_object};
    use crate::sql_storage::SqlError;

    /// The exact text a Durable Object's SQLite surfaces through the thrown
    /// `Error`'s `message` when the uniqueness an append condition rests on is
    /// violated. Constructed here rather than round-tripped through a live
    /// object, so this artefact does not wait on the `workerd` runner.
    const CONSTRAINT_TEXT: &str = "UNIQUE constraint failed: event.position";

    /// A failure that is emphatically *not* a conflict.
    const TRANSPORT_TEXT: &str = "network connection lost";

    /// One migrated store over a fresh object, reached the only way there is.
    fn open() -> (crate::sql_storage::SqlStorage, CloudflareEventStore) {
        let sql = durable_object();
        let store = CloudflareEventStore::new(sql.clone());
        store.migrate().expect("the schema applies");
        (sql, store)
    }

    fn event(event_type: &str) -> Event {
        Event::new(event_type.to_owned(), &b"payload"[..]).expect("a valid event type")
    }

    fn condition_on(event_type: &str) -> AppendCondition {
        AppendCondition::new(Query::from_item(
            QueryItem::of_types([event_type.to_owned()]).expect("a valid query item"),
        ))
    }

    /// **The predicate the whole artefact turns on**, and the reason AC-004 can
    /// fail: everything below reads the error through this one function, and it
    /// touches nothing a downstream crate could not.
    ///
    /// `Display` on the public error plus the public
    /// [`source`](core::error::Error::source) chain — no private field, no
    /// `pub(crate)` helper, no `#[cfg(test)]` back door. A test that reached
    /// into the type would keep passing after the information stopped being
    /// recoverable, which is precisely the regression it exists to catch.
    ///
    /// `None` means "this did not arrive on the `Store` channel at all".
    fn what_the_store_said(error: &AppendError<CloudflareEventStoreError>) -> Option<String> {
        let AppendError::Store(store) = error else {
            return None;
        };
        let mut rendered = store.to_string();
        let mut source = core::error::Error::source(store);
        while let Some(link) = source {
            rendered.push_str(" | ");
            rendered.push_str(&link.to_string());
            source = link.source();
        }
        Some(rendered)
    }

    /// Whether a caller can recover, from the error alone, *which* failure this
    /// was — not merely that one happened.
    fn names_the_underlying_failure(
        error: &AppendError<CloudflareEventStoreError>,
        expected: &str,
    ) -> bool {
        what_the_store_said(error).is_some_and(|said| said.contains(expected))
    }

    /// AC-001. A constraint violation reaches the caller on the
    /// **`ConditionViolated` channel**, so their next move is "re-read and
    /// rebuild the decision model" and never "retry the transport".
    ///
    /// Note what is *not* asserted: a `ConditionViolated` variant on
    /// `CloudflareEventStoreError`. There is none, and adding one would look
    /// like the fix and be the defect — the contract lifts the conflict signal
    /// out of every adapter's error type before `Self::Error` is constructed.
    #[wasm_bindgen_test]
    async fn constraint_violation_reaches_the_caller_as_condition_violated() {
        let (sql, store) = open();
        arm_throw(&sql, "INSERT INTO event", CONSTRAINT_TEXT);

        let failure = store
            .append(
                &[event("SeatReserved")],
                Some(&condition_on("SeatReserved")),
            )
            .await
            .expect_err("the armed constraint violation refuses the write");

        assert!(
            failure.is_condition_violated(),
            "a constraint violation must arrive as a conflict, not as a transport fault: {failure:?}"
        );
        assert!(
            what_the_store_said(&failure).is_none(),
            "and therefore not on the Store channel at all: {failure:?}"
        );
    }

    /// AC-002. A transport fault reaches the caller **distinguishably**: on the
    /// `Store` channel, still carrying what the store said, so the caller can
    /// retry rather than rebuild.
    ///
    /// The second assertion is the one that matters. An error that arrives on
    /// the right arm and says nothing is indistinguishable from a network fault,
    /// a storage cap, or a binding nobody wired up — and a caller who cannot
    /// tell those apart cannot choose a recovery.
    #[wasm_bindgen_test]
    async fn transport_fault_reaches_the_caller_distinguishably() {
        let (sql, store) = open();
        arm_throw(&sql, "INSERT INTO event", TRANSPORT_TEXT);

        let failure = store
            .append(
                &[event("SeatReserved")],
                Some(&condition_on("SeatReserved")),
            )
            .await
            .expect_err("the armed transport fault refuses the write");

        assert!(
            !failure.is_condition_violated(),
            "a transport fault is not a conflict: {failure:?}"
        );
        assert!(
            matches!(
                &failure,
                AppendError::Store(CloudflareEventStoreError::Sql(SqlError::Thrown(_)))
            ),
            "it arrives on the Store channel as a live throw: {failure:?}"
        );
        assert!(
            names_the_underlying_failure(&failure, TRANSPORT_TEXT),
            "and the caller can recover what the store said: {:?}",
            what_the_store_said(&failure)
        );
        assert!(
            !names_the_underlying_failure(&failure, "constraint failed"),
            "without it reading as a conflict"
        );
    }

    /// AC-004. The named wrong error shape, and the same predicate rejecting it.
    ///
    /// This is **not** the blunt mutant — an error whose `Display` renders "a SQL
    /// error occurred" — but the subtle one a careful implementer reaches
    /// honestly: a classifier that distinguishes correctly *inside* `append`,
    /// uses the answer to pick the right `AppendError` arm, and then throws the
    /// evidence away. It satisfies AC-001, it satisfies the `Store`-arm half of
    /// AC-002, and every other check in this repository passes against it.
    ///
    /// Without this control the two tests above are a rule no adapter can fail,
    /// which is the decorative shape the house rules name. It is the same reason
    /// `the_probe_is_not_vacuous` exists one module up.
    #[wasm_bindgen_test]
    async fn an_evidence_discarding_classifier_is_rejected() {
        let (sql, store) = open();
        arm_throw(&sql, "INSERT INTO event", TRANSPORT_TEXT);

        let real = store
            .append(
                &[event("SeatReserved")],
                Some(&condition_on("SeatReserved")),
            )
            .await
            .expect_err("the armed transport fault refuses the write");

        // The wrong shape: right arm, evidence discarded. Built *from* the real
        // failure so the only difference between them is the thing under test.
        let flattened: AppendError<CloudflareEventStoreError> =
            AppendError::Store(CloudflareEventStoreError::CorruptTags);

        assert!(
            names_the_underlying_failure(&real, TRANSPORT_TEXT),
            "the real error names the failure"
        );
        assert!(
            !names_the_underlying_failure(&flattened, TRANSPORT_TEXT),
            "and the evidence-discarding shape does not — so the assertion can fail"
        );
        assert_eq!(
            flattened.is_condition_violated(),
            real.is_condition_violated(),
            "even though the wrong shape picks the same arm, which is why the arm alone is not enough"
        );
    }

    /// AC-003. The reconstruction is reachable by a **downstream** consumer:
    /// generic code binding the bare `EventStore` — the weaker flavour, which
    /// accepts both — over nothing but this crate's public surface.
    ///
    /// Its value is at compile time. If the fact stopped being reachable without
    /// a private field or a `pub(crate)` helper, this function would stop
    /// compiling rather than quietly keep passing.
    #[wasm_bindgen_test]
    async fn the_distinction_is_reachable_from_outside_the_crate() {
        async fn classify_like_a_consumer<S: EventStore>(
            store: &S,
            events: &[Event],
            condition: &AppendCondition,
        ) -> &'static str
        where
            S::Error: core::fmt::Display,
        {
            match store.append(events, Some(condition)).await {
                Ok(_) => "accepted",
                Err(error) if error.is_condition_violated() => "rebuild",
                Err(AppendError::Store(error)) if !error.to_string().is_empty() => "retry",
                Err(_) => "cannot tell",
            }
        }

        let (sql, store) = open();
        let batch = [event("SeatReserved")];
        let condition = condition_on("SeatReserved");

        arm_throw(&sql, "INSERT INTO event", CONSTRAINT_TEXT);
        assert_eq!(
            classify_like_a_consumer(&store, &batch, &condition).await,
            "rebuild"
        );

        arm_throw(&sql, "INSERT INTO event", TRANSPORT_TEXT);
        assert_eq!(
            classify_like_a_consumer(&store, &batch, &condition).await,
            "retry"
        );

        assert_eq!(
            classify_like_a_consumer(&store, &batch, &condition).await,
            "accepted",
            "and with nothing armed the write simply lands"
        );
    }

    /// EC-001, as an assertion. An *unclassifiable* throw must not collapse into
    /// a silent "not a violation" — a caller who is told "transport" about a
    /// conflict retries forever against a condition that will never pass.
    ///
    /// The shape that reaches this is a thrown value `worker` builds out of Rust
    /// rather than out of a throw: there is no live JS value behind it, so the
    /// property lookup has nothing to interrogate and the cached message is all
    /// there is. It still arrives on the `Store` channel carrying that message,
    /// which is the honest answer — "the store failed and this is what it said"
    /// — rather than a fabricated verdict.
    #[wasm_bindgen_test]
    async fn an_unclassifiable_throw_still_says_what_happened() {
        let (sql, store) = open();
        arm_throw(&sql, "INSERT INTO event", "");

        let failure = store
            .append(
                &[event("SeatReserved")],
                Some(&condition_on("SeatReserved")),
            )
            .await
            .expect_err("the armed throw refuses the write");

        assert!(
            !failure.is_condition_violated(),
            "an empty message is not evidence of a conflict: {failure:?}"
        );
        assert!(
            what_the_store_said(&failure).is_some(),
            "and it still arrives on the Store channel rather than vanishing: {failure:?}"
        );
    }
}

/// Compiled proof that every path this crate promises a caller actually
/// resolves from outside it — and the statement of what that promise is not.
///
/// **Type identity and discoverability**, and nothing more. A consumer of this
/// crate necessarily has `worker` in their own manifest, because they write the
/// `#[durable_object]` class the README's example takes a `&worker::State` from;
/// so the two copies are guaranteed to exist and are unified by nothing but
/// luck. Re-exporting is what turns that luck into a path. It is not a
/// substitute for their dependency — features this crate did not enable do not
/// arrive through it — and it is not a claim about which versions travel
/// together.
///
/// ```
/// fn state(s: &happenstance_cloudflare::worker::State)
///     -> &happenstance_cloudflare::worker::State { s }
/// # fn main() {}
/// ```
///
/// ```
/// fn thrown(e: happenstance_cloudflare::worker::Error)
///     -> happenstance_cloudflare::worker::Error { e }
/// # fn main() {}
/// ```
///
/// ```
/// fn bound<S: happenstance_cloudflare::happenstance_core::EventStore>(_s: S) {}
/// # fn main() {}
/// ```
#[cfg(doctest)]
mod reexported_paths {}

// Appended last, so no cited line above moves.

/// The ingest store, built from the object's `DurableObjectState`, behind the
/// `sync` feature (#108 part E).
#[cfg(feature = "sync")]
#[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
pub use event_store::CloudflareIngestStore;

/// Re-exported for the reason [`happenstance_core`] is, under the `sync`
/// feature: `impl IngestStore for CloudflareIngestStore` puts the port's
/// `IngestGroup`, `Ingested`, `IngestError` and `Watermark` in this crate's
/// public signatures.
#[cfg(feature = "sync")]
#[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
pub use happenstance_sync;

// The Durable Object as a sync peer over HTTP (#130). Its documentation is the
// module's own, so its links resolve in the module.
#[cfg(feature = "sync")]
#[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
pub mod sync_http;

// The object's synchronous transaction, which the ingest store and the
// projection store both commit through.
#[cfg(any(
    feature = "sync",
    feature = "projection-store",
    all(test, target_arch = "wasm32")
))]
mod transaction;

// The projection store (#453). Its documentation is the module's own.
#[cfg(feature = "projection-store")]
#[cfg_attr(docsrs, doc(cfg(feature = "projection-store")))]
pub mod projection_store;
