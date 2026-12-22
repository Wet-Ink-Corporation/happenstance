# Baseline audit before sign-off — 2026-12-20

Pinned to `331fef0` (`0.9.0`, workspace version; `[Unreleased]` in the CHANGELOG).
Lifecycle: dated, pinned, **immutable, superseded rather than edited**, like the
other reviews in this directory.

**Question asked:** is happenstance fit for purpose as the baseline that 1.0 will
freeze, and what technical debt, gaps, inefficiencies or missed opportunities stand
between it and sign-off?

**Method.** Six parallel reviews, each scoped to one area and read-only:

- core and the typed layer;
- the SQL adapters;
- sync and Cloudflare;
- both testkits;
- xtask, CI and process;
- docs and examples.

The headline claims were then re-checked by hand. That meant reading the code, a
local baseline gate, and live reproductions against PostgreSQL 17 in a disposable
container, using this repository's own migrations.

Every finding carries one of two marks:

- **[R]** reproduced or re-read by the auditor;
- **[C]** confirmed by a reviewer from the code, but not reproduced.

Nothing here is speculation presented as fact. A claim that rests on reasoning
alone says so.

Items already tracked in GitHub Issues are not repeated unless this audit found
them wrong or under-scoped: #535, #527, #496, #492, #455, #454, #453, #451, #406, the
phase 19, 20 and 22 tracks, and #550.

---

## 1. Verdict

**Not yet.** The workspace is unusually disciplined, and most of the 1.0 surface is
sound:

- Panics in production code are limited to `const` validators and documented
  invariants.
- Every identifier is a validating newtype, and wire formats round-trip only through
  those constructors.
- `#[non_exhaustive]` is applied consistently.
- Ports are sealed where they should be.
- The conformance suites prove their own rules with mutants.
- The release path uses OIDC and pins every action to a commit SHA.
- The local gate is green (§2).

**But `happenstance-postgres` does not deliver the two guarantees it exists for,**
and both failures were reproduced against a live server (§3):

1. **ES-10, position-order visibility.** It is not bought by the `xid8` frontier as
   implemented. The probe that was taken as evidence passes because of a
   side effect of a fresh sequence.
2. **A conditional append is not checked against a concurrent unconditional append.**
   Two `SeatTaken` events commit under a guard that forbade the second.

`happenstance-neon` uses the same frontier predicate. Its window is narrower but is
not closed (by reasoning).

Neither defect is caught by the conformance suite. That is the more important
finding: the bar every adapter must clear has a hole exactly where the
non-serialising adapter was built to test it.

Apart from these two, what stands between 0.9.0 and a signed-off baseline falls into
four groups:

- **API decisions that become majors after 1.0** (§4): wire-version range, the
  testkit's public shape, a `NeonConfig` knob, store identity on the port.
- **A small number of real bugs** (§5): the reference memory store, the test DSL,
  sync stalls, and docs that teach a read model which corrupts on restart.
- **Release-path ordering and versioning contradictions** (§6).
- **Documentation and process debt** (§7–§8). This is large in volume but low in risk.

---

## 2. Baseline gate at `331fef0` [R]

| Step | Result |
|---|---|
| `cargo fmt --all --check` | pass |
| `cargo clippy --workspace --all-targets --all-features -- -D warnings` | pass |
| `cargo test --workspace --all-features --no-fail-fast` | pass: 212 test binaries, 0 failures |
| `cargo doc --workspace --all-features --no-deps` | pass |

The test run printed **133 `SKIP` lines**. They are declined capabilities: no live
Postgres or Neon here, `MID_BATCH_FAULT` declined by scope, and so on. That is
expected locally, but it bears on §3.3. A green local run proves less about the
non-serialising adapters than it appears to.

Escape hatches in production `src/` (outside test modules): zero `unwrap`. The
`panic!` sites are the `const fn from_static` validators in `tag.rs`, `event.rs` and
`projection.rs`, which become compile errors in const context. Two `expect`s carry
documented invariants: `postgres/src/event_store.rs:1094` and
`postgres/src/read_stream.rs:200`. Four `expect`s write to a `String`:
`sqlite/src/query_sql.rs`. Nothing panics on input.

---

## 3. Blockers

### 3.1 Postgres: the `xid8` frontier does not deliver ES-10 [R]

**Where:**

- `crates/happenstance-postgres/src/event_store.rs:238`: the predicate,
  `xact_id < pg_snapshot_xmin(pg_current_snapshot())`.
- `event_store.rs:1154-1166` (`allocate_positions`): `nextval` runs as its own
  statement, before the `INSERT`.

**Why.** The frontier hides only rows whose writer has a transaction id at or above
the oldest in-flight xid. That is sound only if **xid order equals position order**,
and nothing makes it so:

- Postgres assigns an xid lazily, at the first write.
- `nextval` assigns one only on the calls where it WAL-logs the sequence, which is
  the first call and then every 32nd (`SEQ_LOG_VALS`).

So a writer that has drawn its positions usually holds no xid, and holds the
frontier back for nobody.

**Reproduction.** Two interleaved `psql` sessions against the four shipped
migrations. The reader uses the shipped predicate verbatim.

```
-- sequence warmed with 40 nextval calls first
A: BEGIN; SELECT nextval('event_position_seq');   -- 41
A: SELECT pg_current_xact_id_if_assigned();         -- NULL
B: BEGIN; INSERT … VALUES (nextval(…) /* 42 */, …); COMMIT;
reader (frontier): [42]
A: INSERT … position 41 …; COMMIT;
reader (frontier): [41,42]     -- 41 appeared beneath an observed 42
```

**Consequence.** A projection checkpoint taken at 42 never sees 41. The read model
loses an event, silently.

**Why the evidence said otherwise.** The same script on a **fresh** sequence
reproduces the shipped probe's result exactly: `[]`, then `[1,2]`. Writer A's
first-ever `nextval` WAL-logs the sequence, so A got xid 774 by accident. That is the
situation `crates/happenstance-postgres/tests/naive_arm_probe.rs:73-101` constructs,
since every fixture starts from a fresh sequence.

So the probe proves the frontier works only for the one `nextval` in 32 that logs.
This also undercuts the settled status of
`.kb/open-questions/off-poll-adapter-visibility-defect-undetected.md`, which leans on
"the shipped store never does".

**Neon** (`crates/happenstance-neon/src/event_store.rs:196`) uses the same
predicate. There `nextval` runs inside the `INSERT`, so the window is one row's
evaluation rather than one round trip. The xid-order and position-order argument
still fails across two concurrent statements. This is by reasoning; not reproduced
over HTTP.

**Direction.** This needs a decision record that reopens ADR-0024, not a patch.

- **Cheapest sound shape seen:** make allocation an ordered critical section, so xid
  order equals position order. That is, in one round trip:
  `pg_advisory_xact_lock(k)` → `pg_current_xact_id()` → `nextval`s.
  - It serialises allocation only, not whole transactions, so it is not the
    constant-advisory-lock arm ADR-0024 measured at 0.033 of baseline.
  - That cost claim has not been measured; measure it.
- **Fix the probe:** warm the sequence and assert
  `pg_current_xact_id_if_assigned() IS NULL` after the slow writer's `nextval`. Then
  it falsifies the shipped arm today, and passes only once the fix lands.

### 3.2 Postgres: a conditional append misses a concurrent unconditional append [R]

**Where:** `crates/happenstance-postgres/src/event_store.rs:793-797, 969-1011`.

- Unconditional appends run at `READ COMMITTED`, on the premise that they "cannot
  conflict with anything".
- Conditional appends run `SERIALIZABLE`.

**Why.** Postgres SSI tracks read/write dependencies **only between `SERIALIZABLE`
transactions**. A `READ COMMITTED` writer inserting into a serializable reader's
predicate is invisible to the conflict check.

**Reproduction.** Same container, shipped schema:

```
C: BEGIN ISOLATION LEVEL SERIALIZABLE;
C: SELECT max(position) FROM event WHERE event_type='SeatTaken';  -- none
U: BEGIN; INSERT SeatTaken at nextval (=1); COMMIT;               -- READ COMMITTED
C: INSERT SeatTaken at nextval (=2); COMMIT;                      -- succeeds
final log: 1 SeatTaken, 2 SeatTaken
```

C's condition, "no SeatTaken after `None`", was violated when it committed, and it
committed anyway.

**Who writes unconditionally:**

- Any application `append(…, None)`.
- `happenstance-sync` ingest (`crates/happenstance-postgres/src/ingest.rs:29`), which
  means **every replicated event**.

A store that is a sync hub and also takes conditional commands is exactly this mix.

**The asymmetric case [C].** Two conditional appends whose boundaries overlap in one
direction only also form no SSI cycle. The reviewer argues this from SSI semantics;
it was not reproduced here.

**Direction.**

- Either every append that could match someone's guard participates in SSI, meaning
  unconditional appends and ingest also run `SERIALIZABLE`, with its cost measured;
- or conditional appends evaluate behind an ordering that waits out in-flight
  predecessors (which the §3.1 fix may provide).

Add testkit rules for the two mixes below, each with a mutant that the current
Postgres arm is:

- conditional against an unconditional writer;
- conditional against an asymmetric-boundary conditional writer.

`crates/happenstance-testkit/src/concurrency.rs` covers same-boundary, disjoint and
unconditional-only contention, but not these mixes.

### 3.3 The conformance suite could not have caught either [R]/[C]

- **§3.1:** the ES-10 rule (`nothing_below_an_observed_position_appears_later`)
  passes a naive arm with the predicate removed. The open question above already
  records this.
- **§3.2:** no rule mixes conditional and unconditional writers.
- **Skips can stand in for coverage [C].** A fixture that declines
  `READ_YOUR_OWN_WRITES` without overriding `settle_frontier` turns **83 rules into
  `SKIP` while reporting green**:
  - `Fixture::settle_frontier` defaults to `Settled::Nothing` at
    `crates/happenstance-testkit/src/contract.rs:730`;
  - 91 `settle!` sites sit in `suite.rs` and 6 in `concurrency.rs`.
  - CF-42's only guard is this workspace's own CI, which fails on any `SKIP` in the
    live jobs. An outside adapter gets no such guard.

**Direction:**

- A per-mount meta-test, beside `every_declined_capability_is_stated_by_this_fixture`,
  that fails when `READ_YOUR_OWN_WRITES` is declined and `settle_frontier` answers
  `Nothing`.
- An explicit 1.0 disposition for the ES-10 detection gap: either an accepted risk
  written into the clause, or a fixture hook that can hold a writer between
  allocation and commit.

---

## 4. API decisions that become majors after 1.0

| # | Finding | Where | Mark |
|---|---|---|---|
| 4.1 | **Wire format accepts exactly one version.** Every peer must upgrade in lockstep after 1.0. That is wrong for the local-first scenarios, where offline devices lag a hub. `CodecError::UnsupportedVersion` is classed `Stop`, while `WireError`'s doc says a receiver may park and retry after an upgrade. **Do:** accept a range (`MIN_SUPPORTED_FORMAT_VERSION..=FORMAT_VERSION`) and class a future version as `Park`. | `happenstance-sync/src/wire.rs` (`check_format_version`), `wire/codec.rs` | [C] |
| 4.2 | **`NeonConfig::with_isolation` is public and governs the conditional append.** `ReadCommitted` brings back "both racers insert", and `RepeatableRead` allows write skew, both silently. **Do:** remove it, or pin conditional appends to `SERIALIZABLE` whatever it says. | `happenstance-neon/src/config.rs:71-86,143-146`; used at `event_store.rs:886` | [C] |
| 4.3 | **`EventStore` carries no store identity.** `Source::new(&b, a_id)` compiles and defeats the PS-40 pin. Adapters already expose `store_id()` with three different signatures. After 1.0, a new trait method needs a default body, and there is no sensible default for this one. **Do:** add it now, while every implementor is in-tree, or record that the asymmetry is permanent. | `happenstance/src/source.rs:9-35`; ADR-0109 | [C] |
| 4.4 | **Testkit public shape.** The two testkits fail in incompatible ways: event-store rules panic, sync rules return `Violation`. There are 25 near-identical emitter macros, each a promised name under CF-41, and no `ignore = "reason"` arm, so Postgres and Neon hand-copy emitters. `SECOND_HANDLE` is a MUST spelled as a declinable `Capability`. Only 32 failure messages in `suite.rs` name a clause, and `append_ok`/`read_ok` panic at the helper's location (181 and 131 call sites). **Do:** settle these before 1.0 freezes them. | `happenstance-testkit/src/{suite,contract,lib}.rs`, `postgres/tests/postgres_conformance.rs:64-115` | [C] |
| 4.5 | **`serve_sync_request` is typed to the default `Accept` rule.** A Durable Object hub cannot use the adjudication hook (SY-7) through the shipped helper. **Do:** make it generic over `A: Adjudicate`. | `happenstance-cloudflare/src/sync_http.rs` | [C] |
| 4.6 | **Test-only modules are public API.** `#[doc(hidden)] pub mod host` includes `arm_throw`/`arm_throws`, which panic on a real isolate, and `pub mod send_shape` holds compile probes. **Do:** move them behind a `__test-host` feature. | `happenstance-cloudflare/src/lib.rs:539-544` | [C] |
| 4.7 | **No schema version stored in Postgres or Neon.** `apply` is `IF NOT EXISTS` only. An older binary cannot detect a newer schema, which SQLite can (`sqlite/src/event_store.rs:1835-1853`). An unrelated pre-existing `event` table is silently accepted. There is also no route for a non-additive migration, which §3.1's fix may need. **Do:** a `schema_version` row in `store_meta`, checked on first use. | `happenstance-postgres/src/migration.rs:116-160`, `happenstance-neon/src/migration.rs` | [C] |
| 4.8 | **Typed-layer metadata.** `commit` always writes `codec::frame::<C>(None)`. `frame` is `pub(crate)`, and `Delivered` exposes no metadata. So correlation, causation and actor ids cannot travel through the typed layer. This is additive and can follow 1.0, but users will expect it on day one. | `happenstance/src/command.rs:547`, `codec.rs:392` | [R] |

---

## 5. Bugs and incorrect guidance

| # | Sev | Finding | Where | Mark |
|---|---|---|---|---|
| 5.1 | High | **The canonical projection examples corrupt a read model on restart or retry.** They keep the total on `self` (`self.sold += 1; batch.write("sold", self.sold)`). After a restart `sold` is 0 and overwrites the stored total. After a rolled-back chunk, `self` is not rolled back, so the retry double-counts. The runner doc's claim that any chunk size "cannot produce a wrong" read model is false under this pattern. Root cause: `MemoryProjectionBatch` exposes no read, since its read-through is `conformance`-only. **Do:** a public `get`/`add` on the batch, rewrite the examples as read-modify-write through the batch, and state on `Projection::apply` that state on `self` is neither rolled back nor persisted. | `happenstance/src/runner.rs:166, 384-385, 944-946`; `policy.rs:64-65`; `docs/upgrading-to-0-8.md:147` | [R] |
| 5.2 | Medium | **`MemoryEventStore::restore` + `append` can reissue positions and `EventId`s.** `append` numbers from `stored.len()`, and `restore` accepts any `SequencedEvent`s unchecked. Restore `[1,3]` and append: the new event gets position 3 and a duplicate `EventId`. Restore `[1,5]` and the next position is 3, below the head. **Do:** number from `last().position.next()`, and refuse non-increasing input in `restore`. | `happenstance-core/src/memory.rs:163-168, 400-416` | [R] |
| 5.3 | High | **A sync pull can stall silently, and the defaults make it easy to hit.** `StoreSyncPeer::new` declares `PeerLimits::minimum()`, which is 128 events and 64 KiB. A head group bigger than that makes every pull return an empty page with the same token. `Edge::run` reads that as quiet and returns `Ok`, with no `last_failure`. One local append of 129 events stops every puller. The push side parks loudly in the same situation. `MemorySyncPeer` reports `Events(n)` here; `StoreSyncPeer` reports `Unknown`. **Do:** derive limits from the store's ceilings, classify an unfittable head group as `Park`, and make the two peers agree. | `happenstance-sync/src/store_peer.rs:204-208, 318-342`; `runner/drive.rs:121,153` | [R] (code path) |
| 5.4 | Medium | **`testing::Given::when` skips the boundary and encode checks `commit` enforces.** A decision that emits an out-of-boundary event, or one that fails to encode, passes its unit test and fails in production. **Do:** run the same `encode` helper in `when`. | `happenstance/src/testing/mod.rs:180-240` vs `command.rs:530-548` | [C] |
| 5.5 | Medium | **The Cloudflare byte budget is applied after the read.** `read_write_groups` loads up to `max_events` full rows, payloads included, and trimming to `max_batch_bytes` happens afterwards. At the 1 MiB payload ceiling that is about 129 MiB per default pull, against a 128 MB isolate. The OOM is plausible, not measured; it surfaces as a 500, classed `Transient`, so the edge retries forever. **Do:** push the byte budget into the cursor. | `happenstance-cloudflare/src/event_store/write_group/read.rs`, `store_peer.rs:316-335` | [C] |
| 5.6 | Medium | **The envelope allowance is sized on a false premise.** "8 KiB per event" is the stated assumption. The adapters' own tag ceilings allow about 32 KiB per event (SQLite) and about 256 KiB (Durable Object). A legitimate group of about 5 heavily tagged events gets a 413, cannot be halved, and parks the edge. After a split, the halved cap is never reset (`runner.rs:476`). | `happenstance-cloudflare/src/sync_http.rs` (`ENVELOPE_ALLOWANCE`) | [C] |
| 5.7 | Low | **`run_projection` silently promotes a `Rebuilding` checkpoint to `Live`** (`fan_out.rs:391` likewise). | `happenstance/src/runner.rs` | [C] |
| 5.8 | Low | **A checkpoint id is an FNV digest of the query.** Adding a variant to `EVENT_TYPES` therefore mints a new checkpoint, which reads `NeverRun` and replays history onto rows that were never cleared. Scope changes are documented; event-type changes get one module sentence. **Do:** record the digest by name and report a change, as `SourceChanged` does. | `happenstance/src/checkpoint.rs` | [C] |
| 5.9 | Low | **`MemoryEventStore` store ids are a millisecond salt plus a counter,** and the salt is 0 on `wasm32-unknown-unknown`. `MemorySyncPeer` replicates these ids and dedupes on them. **Do:** document it, or steer replicated use to `with_store_id`. | `happenstance-core/src/memory.rs` (`next_store_id`) | [C] |

---

## 6. Release path

| # | Sev | Finding | Where | Mark |
|---|---|---|---|---|
| 6.1 | High | **The versioning model contradicts the release tooling.** CF-32, the CHANGELOG preamble and the testkit manifest say `happenstance-testkit` "has its own version", and ADR-0066 says crates version independently after 1.0. But `release.yml:58-77` fails unless all nine crates equal the tag, and `scripts/release-notes.sh` says they share one number. In practice the testkit is `0.9.0` like everything else, and `Cargo.toml:6-8` says four crates inherit the workspace version when eight do. At 1.0, "a new rule is a minor" plus "pin exactly" means any adapter on `^1` can go red on `cargo update`. **Do:** decide lockstep or independent for 1.x, and make CF-32, `release.yml`, the notes script and the CHANGELOG agree. Scope #195 to include this. | `.github/workflows/release.yml:58-77`; `crates/happenstance-testkit/Cargo.toml:36`; `CHANGELOG.md:20-23` | [R] |
| 6.2 | Medium | **The changelog section is validated after publishing.** `github-release` extracts the notes after `publish` has uploaded all nine crates, and its own comment says so. At HEAD the section is still `## [Unreleased]`, so tagging `v0.9.0` now would publish and then fail. The nine-crate list is also written twice in `release.yml` and not reconciled against `PUBLISHABLE`. **Do:** run `release-notes.sh` in the `publish` job before `cargo publish`, and extend `package.rs`'s `reconcile` to read `release.yml`. | `release.yml:66-70, 88-92, 105-110` | [R] |
| 6.3 | Medium | **No recovery procedure for a partial publish.** One `cargo publish` covering nine crates is not atomic, and a re-run fails on the crates already uploaded. The repository cannot show whether tag protection or required reviewers are set on the `crates-io` environment; the owner should confirm both. | `release.yml:88-92` | [C] |

---

## 7. Performance and operability

| # | Sev | Finding | Where | Mark |
|---|---|---|---|---|
| 7.1 | Medium | **The decision fold rebuilds its query for every event and buffers the whole boundary.** `absorb` calls `self.query()` per event, which clones and sorts every type and tag (per component, for tuples). `commit_with` collects the boundary into a `Vec` before folding; the runner deliberately streams, and the command loop does not. Both fixes are internal. | `happenstance/src/boundary.rs`, `composition.rs`, `store.rs` (`read_decision_model`) | [C] |
| 7.2 | Medium | **SQLite blocks the async worker.** `append`, `head` and `contains_event_id` call rusqlite and `std::sync::Mutex::lock` on the executor thread, and `BEGIN IMMEDIATE` may wait the full 15 s busy timeout. This is a deliberate choice (ES-23 cancellation safety), but on a current-thread runtime it stalls everything. One connection serves reads and writes, so WAL's concurrent readers go unused. **Do:** at minimum document `block_in_place` or a dedicated runtime; consider a read connection. | `happenstance-sqlite/src/event_store.rs:2150-2213`; `connection.rs:120` | [C] |
| 7.3 | Medium | **A Postgres read stream can buffer more than 1 GiB and pins a connection.** It fetches 1,024 rows each time, and each row can be 1 MiB of data plus unbounded metadata. The stream also holds a `REPEATABLE READ` transaction and a pool slot for its lifetime, which pins the vacuum horizon. Once §3.1 is fixed, keyset paging under a first-page `head` bound becomes snapshot-safe and removes both problems. It would also let Neon page instead of failing `ResponseTooLarge` past 64 MiB. | `happenstance-postgres/src/read_stream.rs:134, 189-222`; `neon/src/event_store.rs:1407-1418` | [C] |
| 7.4 | Medium | **Sync traffic is duplicated.** Echoes go in both directions, with no origin filter on push. `runner::Watermark` omits the resume token, so an edge restored from it, which includes every evicted Durable Object, re-pulls the far log from the start. On the Durable Object each skipped duplicate costs `INSERT` + `DELETE` and burns an `AUTOINCREMENT` position. **Do:** persist the token, filter echoes, and allow a point lookup before staging inside `transactionSync`, which ADR-0098's race argument does not cover. | `happenstance-sync/src/runner/{run,watermark}.rs`; `cloudflare/src/event_store/ingest.rs` | [C] |
| 7.5 | Low | **Postgres conditional appends take about six round trips;** Neon folds the same work into two. Fusing the guards into one `UNION ALL`, and identity plus `nextval` into the `INSERT`, would also narrow §3.1. Plausible, not measured: `tags @> …` on GIN alone scans a long-lived tag's whole history, where SQLite has `(tag, position)`. | `happenstance-postgres/src/event_store.rs:969-1060` | [C] |
| 7.6 | Low | **Neon retries a `40001` with no backoff or jitter,** where the Postgres adapter measured that it needs both. | `happenstance-neon/src/event_store.rs:959-978` | [C] |
| 7.7 | Low | **No `tracing` anywhere.** The runner's own doc says a rebuild over a large log "is indistinguishable from a hang". **Do:** optional spans on commit retries, appends and runner chunks, behind a feature. | `happenstance/src/runner.rs:1001-1006` | [C] |

---

## 8. Documentation and consumer experience

The opening path is good: `docs/first-encounter.md`, the quick start and the
`happenstance` crate root are short, compiled by the gate, and free of jargon. The
problems start at the step a real user needs next.

1. **No Postgres path from start to finish.** No example uses Postgres. Its README
   snippet is `rust,ignore`, and the crate root's only compiled block is a `head()`
   bound. **Do:** a compiled "pool → migrate → `commit` → `run_projection`" block, and
   a Postgres example run by `live-postgres`. [C]
2. **Adapter docs.rs landing pages read as engineering records.** Before any usage,
   readers get status, conformance accounting, clause, ADR and issue numbers, and
   `publish = false` history.
   - Reference counts: neon 29, postgres 28, sync 28, cloudflare 19, sqlite 18.
   - The SQLite crate-level doc has no code block at all.
   - **Do:** reorder to: what it is → features → compiled usage → caveats → "how we
     know". [C]
3. **Stale or wrong claims [R].**
   - Four "Status: `0.8.0`" lines remain: `core/README.md:14`, `sqlite:14`,
     `postgres:14`, `cloudflare:22`.
   - `sqlite/README.md:96-99` calls SY-7 and SY-10 `[PROVISIONAL]`; both are frozen
     (ADR-0108).
   - `sync/README.md:41` gives "38 of 39" `SY` clauses frozen; the spec now has 40.
   - `happenstance/src/lib.rs:87-89` says the runner needs a feature; it hasn't since
     0.5.0.
   - Rule counts disagree: "100-rule" against "108 of 108".
   - **Do:** delete hand-maintained numbers, or lint them.
4. **No upgrade guides for 0.7 or 0.9,** both of which were breaking. [C]
5. **No operating guide:**
   - the projection polling loop (there is no live-tail or subscribe API);
   - migrate-before-deploy;
   - backoff on `Busy`;
   - what to monitor;
   - choosing a codec.

   Also missing: a "what happenstance does not do, and what to do instead" page
   covering snapshots (narrow the boundary), erasure and GDPR, encryption, outbox and
   tenancy. None of these words appears in `docs/`. [C]
6. **Lower priority:**
   - No README in any example.
   - The CHANGELOG is 6,764 lines in an internal voice; a 3–5 line "what this means
     for you" per release would help.
   - `memory` is a default feature of `happenstance`.
   - There is no `prelude`.

   [C]

---

## 9. Infrastructure and process debt

None of this is a correctness risk. All of it is a cost on every future change.

| # | Finding | Mark |
|---|---|---|
| 9.1 | **Advisories in the required gate make unrelated PRs hostage to RustSec publication** (#387 and #496 are symptoms). **Do:** the gate runs `cargo deny check bans licenses sources`; advisories stay on the schedule and the release job. `xtask/src/main.rs:1119-1124`. | [C] |
| 9.2 | **A live external service, Neon, is a required check,** so an outage or expired secret blocks merges. **Do:** require it on `merge_group` and `push: main` only, or make it non-required with an alarm. | [C] |
| 9.3 | **No canary for newer compilers,** no dependabot or renovate for 51 SHA-pinned actions and the cargo graph, and `cargo-hack`/`cargo-deny` installed unversioned. The `msrv` job duplicates the gate while the pin equals the floor. | [C] |
| 9.4 | **About 2,100 `path:N` citations, with the repointing tool uncommitted.** The handover names scratchpad scripts (`specmap2.py`) that are not in the repository. **Do:** commit `cargo xtask repoint`, or move new citations to anchors or symbols. | [C] |
| 9.5 | **xtask is 42.9k lines, with `anyhow` as its only dependency.** It hand-parses TOML, YAML and markdown in five places. The prose linters are 11.4k lines, and `proof.rs` (3.5k) re-verifies closed phases on every gate. Its 712 tests are real. **Do:** allow `toml_edit`/`serde_yaml` in an unpublished crate, retire closed-phase proofs into plain tests, and set a size budget. | [C] |
| 9.6 | **Comment and prose-test weight.** `runner.rs` is 960 of 1,394 lines comments, `store.rs` 706 of 1,377, `projection.rs` 848 of 1,659, and testkit `src` is 47% comments. Tests assert on the order and wording of module docs (`store.rs` `mod module_doc`, `tests/doc_budget.rs`, `doc_surface.rs`, 41 `include_str!`s), so every doc edit is a test edit. Much of the phase history ships to docs.rs. **Do:** prune prose-shape tests to link and compile checks, and move history to ADRs. | [C] |
| 9.7 | **"Current state" surfaces disagree with HEAD.** `runbook/handover.md`'s "As of" names `a58384c1` and still queues ES-29/SY-6 as in flight, although it landed in `331fef0`. It cites an uncommitted audit, and lists a `.kb/decision/` directory that does not exist. CLAUDE.md's map omits `examples/two-devices-one-seat`. `xtask/src/main.rs:1133` says the MSRV is 1.85. | [C] |
| 9.8 | **Governance load.** A newcomer meets roughly: CLAUDE.md (510 lines), CONTRIBUTING (506), runbook (5.1k), RUNBOOK.md (5.7k, frozen), the spec (11.3k), `.kb` (60k), `references` (67k). Three superseded root files are worth moving to `references/history/`: `HANDOVER.md`, `REMEDIATION-HANDOVER.md` and `SESSION-DECISIONS-0.2.0.md`. `.bklg` (30 MB) and `experiments` (18 MB) are 63% of the tracked size. The `backlog` CI job (`ci.yml:305-528`) is dead and still references `REDKILN_TOKEN`. | [C] |
| 9.9 | **The local gate's `cargo hack --no-dev-deps` rewrites manifests,** so stopping it mid-run leaves the tree dirty. **Do:** run it against a temporary copy. | [C] |

---

## 10. Testkit coverage

These are beyond §3.3, and all [C].

- **The sync families have no mechanical "every rule has a mutant" check (CF-1).**
  The event-store, projection and concurrency families do. Every sync rule name does
  appear in some `wrong_*.rs` today, but nothing turns a new rule red until its
  mutant exists.
- **Watermark has no mount macro,** so adapters call the one rule by name and a
  second rule would reach none of them. `restore_conformance!` is mounted only by
  Postgres. There is no checked adapter × family matrix.
- **Three gaps in coverage and reporting:**
  - No rule combines backwards + a window + a limit outside the proptest model, and
    that model runs neither on wasm nor without `proptest`.
  - `query_item_tags_are_and` and `_match_supersets` assert counts, not identities.
  - `read_from_a_gap_position` and the frontier model report `Ran` when they
    partially ran.
- **The proptest seed is fixed forever.** An opt-in seed variable for a nightly run
  would explore new cases.

---

## 11. What is done well

This is recorded so that sign-off is balanced, and so these are kept:

- **Type-level discipline.** Validating newtypes with bidi and C1 rejection in a
  `const` validator; `NonZeroU64` positions with `checked_add`; a sealed `Boundary`;
  `#[non_exhaustive]` throughout; wire deserialisation only through constructors.
- **Constraint 3 is held by two tests that each reject a different refactor,**
  exactly as CLAUDE.md describes.
- **Errors classify meaningfully.** `Busy` / `Store` / `ConditionViolated`; sync's
  `Stop` / `Park` / `Transient` with one status table; every runner error carries
  `Progressed`.
- **Sync ingest is idempotent** on the `(origin_store, origin_position)` key, the
  Durable Object's ingest is one `transactionSync`, and request bodies are read
  under a streaming cap.
- **SQLite is fit for 1.0.**
  - `BEGIN IMMEDIATE` serialisation.
  - A stored schema version that refuses a newer file.
  - A `(tag, position)` index seeded by the most selective tag.
- **The conformance machinery proves itself.** The mutation registry is exact in both
  directions and needs a conformant control. Spec-trace runs both ways. There are no
  literal positions, no clocks and no sleeps in rules, and contenders are
  barrier-gated.
- **Supply chain and release.** SHA-pinned actions with a lint; OIDC publishing; a
  tag-on-main check; `async-trait` banned in `deny.toml`; 382 packages with modest
  duplication.
- **Docs.** Every Rust block in the READMEs and `docs/` is compiled by the gate.
  `first-encounter.md` and the primer track are excellent.

---

## 12. Recommended path to a signed-off baseline

### Before `1.0.0-rc.1`

1. **§3.1 and §3.2.**
   - Write an ADR reopening ADR-0024 and the conditional-append isolation choice.
   - Fix both adapters.
   - Fix `naive_arm_probe` so it uses a warmed sequence.
   - Add testkit rules and mutants for mixed and asymmetric contenders.
   - Re-run the live suites.
2. **§3.3.** The skip-loophole meta-test, and an explicit ES-10 detection disposition.
3. **Majors that cannot be fixed later:**
   - §4.1 wire-version range;
   - §4.2 Neon isolation knob;
   - §4.3 store identity on the port (decide);
   - §4.4 testkit shape;
   - §4.5 generic `serve_sync_request`;
   - §4.6 test-host feature;
   - §4.7 schema version for Postgres and Neon.
4. **Bugs:** §5.1–§5.6.
5. **Release path:** §6.1–§6.3.
6. **Doc accuracy:** §8.3, and a Postgres end-to-end example (§8.1).

### Next version: candidate feature set

These are not debt; they are the evident next features.

- Typed-layer metadata: correlation, causation and actor (§4.8, #492).
- A live tail or subscription API to replace polling loops.
- `#[derive(DomainEvent)]`. It is out of scope by ADR-0033, so revisit that decision
  deliberately.
- Optional `tracing` (§7.7).
- A shipped HTTP `Exchange` and a limits-discovery route for sync.
- A Cloudflare projection store (#453).
- Scoped replication (SY-29).
- An erasure and crypto-shredding story.
- A `prelude`.
- Framework examples (axum).
- Pluggable retry backoff in `Retry`.

### Debt to schedule, not to block on

§7.1–§7.6, §9, §10, and the remainder of §8.
