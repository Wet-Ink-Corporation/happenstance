# Runbook

The plan of record for finishing happenstance. How far each item has got is in GitHub Issues.

**Starting a session? Read [`handover.md`](handover.md) first**, then the status
table below, then your issue. Those are the whole of what a session needs before it
picks up work; an unattended session takes its issue by [`afk.md`](afk.md) (ADR-0088).

## Why this is a directory

Until 2026-09-28 the runbook was one file, `RUNBOOK.md`, and it had reached 5,704
lines. Every session loaded it to find one table, and the table went stale anyway:
phase 12 read `not started` across four published releases, because the prose
around it was too long to re-read and the check on it skipped every release
without a row. The split is a response to both.

**`RUNBOOK.md` is kept, frozen, with its line numbers intact.** About 2,250
`RUNBOOK.md:N` citations across the repository resolve against it — one of them in
ADR-0033's accepted atom, which may not be edited to repoint it — and a file that
shrank would make every one of them point at the wrong text. It is the record of
phases 0–12, and the history behind every ledger here. Read it when a citation
sends you there; do not edit it except to correct a single line in place.

| File | What it carries | Read it |
|---|---|---|
| [`handover.md`](handover.md) | Where the work actually is, the next action, what is waiting on the owner, and the traps | at the start of every session |
| this file | How to use the runbook, the session protocol, the status table; [`afk.md`](afk.md) is the unattended form | at the start of every session |
| [`roadmap.md`](roadmap.md) | Why the remaining phases are in the order they are, and the decisions pending the owner | when choosing or re-ordering work |
| [`ledgers.md`](ledgers.md) | The ADR queue, the open decisions, and the provisional and deferred clause ledgers `cargo xtask lints` holds to the specification | when a clause moves, an ADR is written, or a phase exits |
| [`log.md`](log.md) | Dated session log, newest first | when you need to know what happened, not what is planned |
| `phases/NN-*.md` | One file per open or future phase: goal, work, proof artefact, exit criteria, its own session log | when working that phase |
| [`../RUNBOOK.md`](../RUNBOOK.md) | The frozen monolith: phases 0–12 in full, and every settled row | when a citation points there |

## How to use this

1. **Progress lives in the issue; the plan moves in the commit that moves it.**
   A leaf PR says `Closes #N`; the PR that ticks a phase's exit criteria sets its
   row to `done` and closes its epic. Exit criteria are never issues (ADR-0088).
2. **A phase is done when its proof artefact exists and every exit criterion is
   ticked** — not when the gate is green, which is a precondition, never a criterion.
3. **The specification is current truth; ADRs are history.** Changing a
   `[FROZEN]` clause takes a new ADR, not an edit. Where any file here and
   `spec/SPECIFICATION.md` disagree, the specification wins and the file here is
   fixed in the same commit.
4. **Nothing is deleted from a ledger.** A row the specification now binds cites
   its clause and stays. The monolith keeps every row that existed before the
   split.
5. **A count is spelled with its members or computed by a tool.** A bare number in
   a document this often read is a number nobody re-reads; `cargo xtask
   spec-trace`, `ls .kb/decisions/` and `grep -n '^publish' crates/*/Cargo.toml`
   are the answers that cannot go stale.

## Session protocol

```
1. Read handover.md, the status table, your issue, then `git log --oneline -10`.
2. Run `cargo xtask ci`. Establish the baseline is green before touching anything.
3. Take an issue: the handover's next action, else the `status:ready-for-agent`
   queue (afk.md). Assign it to yourself and name the branch in a comment.
4. Write the phase's ADRs first. Then the code they constrain.
5. Build the proof artefact. If you cannot, the phase is not done — say so in the
   issue rather than ticking the box. A new phase-file box leads with its `#N · `.
6. Reconcile the specification against the code the phase just wrote — the prose
   and citations under the MUSTs, not only the MUSTs.
7. Re-run the gate. Tick exit criteria only in the PR that finishes the phase.
8. Before committing, write the handover (the whole file, in its template). A PR
   that moves the plan adds a dated line to log.md and to the phase's session log.
9. Commit code and plan together. The PR body says `Closes #N` and carries the narrative.
```

Step 8 is the one the monolith did not have, and it is the one that failed: the
monolith's session logs were appended to and its status table was not. The
handover is rewritten whole each time, so a stale one is visibly stale — its
`As of` line names a commit that is not `HEAD`.

## Status

| # | Phase | Depends on | State | Proof artefact | Tracker |
|---|---|---|---|---|---|
| 0 | [Ground clear](../RUNBOOK.md#phase-0--ground-clear) | — | done | a `.crate` carrying its licences and README; `cargo xtask spec-trace` failing on a broken clause | — |
| 1 | [The `!Send` proof](../RUNBOOK.md#phase-1--the-send-proof-and-the-derivation-decision) | 0 | done | one provided body type-checking under both flavours; every rule green against a `!Send` store on `wasm32` | — |
| 2 | [The instrument portfolio](../RUNBOOK.md#phase-2--the-instrument-portfolio) | 1 | done | six crates compiling on their real targets with real associated types | — |
| 3 | [The suite becomes an instrument](../RUNBOOK.md#phase-3--the-suite-becomes-an-instrument) | 1 | done | the mutant registry: every rule has a mutant that fails it | — |
| 4 | [Freeze the contract](../RUNBOOK.md#phase-4--freeze-the-contract-signatures-value-types-and-identity) | 2, 3 | done | `frozen_signatures.rs`, and a `compile_fail` doctest pinning what does not compile | — |
| 5 | [Freeze the wire format](../RUNBOOK.md#phase-5--freeze-the-wire-format) | 4 | done | two `wire.rs` files across `happenstance-core` and `happenstance-sync`, with negative controls asserted by name | — |
| 6 | [Freeze `ProjectionStore`](../RUNBOOK.md#phase-6--freeze-projectionstore) | 4 | done | `CheckpointOnlyStore` failing the projection suite, and two unlike batch shapes passing it | — |
| 7 | [The typed layer and the example](../RUNBOOK.md#phase-7--the-typed-layer-and-the-worked-example) | 4, 6 | done | a `trybuild` compile-fail case: add an event variant, and the fold stops compiling | — |
| — | **`0.2.0-alpha.1`** | 7 | — | released 2026-08-16, since yanked | — |
| 8 | [`happenstance-sqlite`](../RUNBOOK.md#phase-8--happenstance-sqlite) | 4, 6, 7 | done | the concurrency macro green at 64 contenders; an acknowledged write surviving a reopen | — |
| 9 | [Cloudflare Durable Object](../RUNBOOK.md#phase-9--cloudflare-durable-object) | 2, 4 | done | every rule green on `wasm32` against a `node:sqlite` `DurableObjectState` shim — not `workerd`, whose run is phase 17's sibling job (ADR-0066) — with a real `worker::Error`-carrying error type | — |
| 10a | [Postgres event store](../RUNBOOK.md#phase-10--happenstance-postgres-and-happenstance-neon) | 2, 4, 6 | done | the concurrency macro green on a store that does not serialise its writers, with the visibility cost measured | — |
| 10b | [Postgres projections, and Neon](../RUNBOOK.md#phase-10--happenstance-postgres-and-happenstance-neon) | 2, 4, 6 | done | no `todo!()` left on either crate; Neon's capability declines stated; `LivePostgresProjectionStore` passing all seventeen rules | — |
| 11 | [Ladybug projection store](../RUNBOOK.md#phase-11--ladybug-projection-store) | 6 | done | the projection suite green on a non-SQL batch against the real driver. Finished, and cannot publish: `lbug` does not build on docs.rs. Retired at phase 17, ADR-0078 | — |
| 12 | [Publish `0.2.0`](../RUNBOOK.md#phase-12--publish-020) | 7, 8, 10a | done | seven crates on crates.io and rendering on docs.rs; `cargo-semver-checks` against a registry baseline | — |
| — | **`0.2.0`** | 12 | — | released 2026-09-10 — seven crates | — |
| — | **`0.3.0`** | 10b, 12 | — | released 2026-09-11 — the projection port frozen (ADR-0063) | — |
| — | **`0.3.1`** | 12 | — | released 2026-09-11 — descriptions only | — |
| — | **`0.3.2`** | 12 | — | released 2026-09-20 — a dependency advisory (`rustls`) | — |
| — | **`0.4.0`** | 17 | — | released 2026-10-11 — the breaking window: every semver break traced to a decision; tagged from the release PR's merge commit (#96, #97) | #87 |
| — | **`0.4.1`** | 17 | — | released 2026-10-12 — a patch cut during phase 17b: the SQLite WAL-conversion fix (#238), six dependency floors that build (#90), VT-14 frozen (#86), and README MSRV sections (#201); semver-checks against `0.4.0` finds nothing | #95 |
| — | **`0.4.2`** | 17b | — | released 2026-10-13 — closes phase 17b, the additive half: `QueryItem::of` (#83), VT-30 frozen and `after` deprecated (#85, ADR-0096), ES-7 frozen with the derivation contract and the floating-deps job (#88, ADR-0092), `StoreLimit::MetadataLen` and Cloudflare's 512 KiB metadata ceiling (#92, ADR-0093), the typed-layer open questions closed by record (#93, ADR-0090, ADR-0091), PS-39 frozen on a live Neon run (#81, ADR-0094), and `contains_event_id` means held (#109, ADR-0095); semver-checks against `0.4.1` finds only the deliberate deprecation | — |
| — | **`0.4.3`** | 17b | — | released 2026-10-14 — a release after phase 17b, cut so Letterpress gets `CloudflareEventStore::remint_identity` (#262 item 3, PR #297): the per-append `StoreId` read, and the `workerd` restart and idle-eviction evidence (#262 items 1 and 2, PRs #303 and #304); semver-checks against `0.4.2` finds nothing, the new method being additive | — |
| — | **`0.4.4`** | 17b | — | released 2026-10-31 — the first release of `happenstance-sync` and `happenstance-sync-testkit`: the ingest port behind a `sync` feature on all four adapters (#108), the `workerd` ingest evidence (#354), and the trailing model for fixtures that decline `READ_YOUR_OWN_WRITES` (#79); semver-checks against `0.4.3` finds nothing in the seven crates already published | — |
| — | **`0.4.5`** | 17b | — | released 2026-10-31 — additive, for Redkiln Core: `SqliteEventStore::open_on` and `remint_identity_on` on a caller-configured connection, and an all-skip ingest that no longer advances positions (#359); semver-checks against `0.4.4` | — |
| — | **`0.4.6`** | 17b | — | released 2026-11-02 — `StoreLimit::TagsPerBatch`, `MIN_SUPPORTED_TAGS_PER_BATCH` and `Fixture::MAX_TAGS_PER_BATCH` (VT-36, CF-40, ADR-0100, #356), with Cloudflare's 262,144 tags-per-call ceiling, a narrowing of published behaviour; and `Fixture::settle_frontier` for fixtures that decline `READ_YOUR_OWN_WRITES` (CF-42, ADR-0099, #338); semver-checks against `0.4.5` | — |
| 15 | [Reconcile the record](phases/15-reconcile.md) | 12 | done | the status lint failing on the pre-split table and passing on this one | — |
| 16 | [Define 1.0](phases/16-define-1-0.md) | 15 | done | the 1.0 charter, with a disposition for every non-frozen clause on a promised surface | — |
| 17 | [The breaking window — `0.4.0`](phases/17-breaking-window.md) | 16 | done | `0.4.0` released, every semver break traced to a decision | #61 |
| 17b | [After the window — the additive half](phases/17b-after-the-window.md) | 17 | done | VT-14, VT-30, ES-7 and PS-39 frozen; the minimal-versions and floating-dependency jobs watched failing once | #62 |
| 18 | [The typed runner leaves its gate](phases/18-typed-runner.md) | 17 | done | the rebuild example compiled with no unstable feature in its graph | #63 |
| — | **`0.5.0`** | 18 | — | released 2026-11-07 — the breaking window phase 18 opened (D9, AFK batch 9; no `0.4.7`): `unstable-projection` removed and the typed runner in every build and under semver (#132), an async `apply` handed a `Delivered<E>` (ADR-0074), a projection's own `type Error` (PS-28), `Chunk` (ADR-0070) and derived checkpoint ids (PS-25), with phase 18's clauses frozen (ADR-0102); the `0.5.0` trace is ten hand rows, the semver tool passing over `unstable-*` features | — |
| — | **`0.5.1`** | 18 | — | released 2026-11-08 — documentation and tooling, no API change: rustdoc that builds again, the testkit's under its default features (#396) and neon's with `--no-default-features` (#409), with a gate step for the testkit (#412), stale feature comments and `.kb` citations corrected (#398, #389), declined reset-refusal reasons restated by scope (#381), a rebuild how-to that drives `run_projection` (#397), live `TRUNCATE` reset tests (#401) and the polling-cost fan-out passes (#400); semver-checks against `0.5.0` | — |
| 13 | [`happenstance-sync` and its testkit](phases/13-sync.md) | 5, 8, 9, 10a, 10b, 12, 17, 18 | done | one suite green against three peers, two of them unlike, and a byte-identical round trip | #64 |
| — | **`0.6.0`** | 13 | — | released 2026-11-09 — phase 13's exit, breaking from `0.5.x`: the runner, `runner::Edge` (#244), with the incarnation check (ADR-0104) and its watermark through the projection port (SY-31, #143); write groups on all four adapters (#420, ADR-0105); `StoreSyncPeer`, `RemoteSyncPeer` and `SendPeer` (#117, #421), `NeonSyncPeer` (#131) and the Durable Object over HTTP (#130); nineteen clauses frozen (ADR-0107) and ADR-0003 no longer provisional (ADR-0106); wire format 3, and each event store's schema moves (migrate, then deploy); the `0.6.0` trace is eleven hand rows, semver-checks against `0.5.1` run on `phase-13` → `main`'s merge commit | — |
| 14 | [Retention and completeness](phases/14-retention.md) | 13, 17 | done | a completeness instrument over an arbitrary retained set, the suite's pass list against it recorded, and the reader experiment's outcome | #65 |
| — | **`0.7.0`** | 14 | — | released 2026-11-16 — phase 14's exit, breaking from `0.6.x`: the adjudication hook, `runner::Adjudicate` on an edge or a `StoreSyncPeer` (#450); a retention gap reported as `FailureClass::Reseed` and `StopCause::RetentionGap` (SY-32, #158), with `SyncError::BelowRetentionFloor` moved from `Stop`; `RemoteSyncPeer` refusing an over-limit push before sending (#452); CF-27's `WithholdingStore` (#144), `Fixture::REMOVAL` and ES-38's and ES-40's rules (#147, #151, #154), `SyncFixture::REOPEN` and `COMPACTION` (#448, #158) and SY-21's rule (#457); ES-39 frozen as the refusal (#156) and seven clauses frozen (ADR-0108); the `0.7.0` trace is hand rows, semver-checks against `0.6.0` run on `phase-14` → `main`'s merge commit | — |
| — | **`0.8.0`** | 14 | — | released 2026-11-20 — breaking from `0.7.x`: a typed projection's checkpoint pinned to its source store (PS-40, ADR-0109, #485); a store records events removed outside the port and ingest skips them, SY-40 minted and frozen (ADR-0110, ADR-0115, #483, #484), with SQLite at schema version 3 and migration 4 on Postgres and Neon; `Projection::scopes` (PS-41); the VT-24, SY-33, SY-2 (#320) and SY-40 rules and a stated `COMPACTION` declension (#480) in the sync testkit; CF-36's breaches from thirteen to three (#100); ADR-0111..0114 accepted; semver-checks against `0.7.0` fires no lint, so the trace is hand rows H1–H8 | — |
| — | **`0.9.0`** | 14 | — | released 2026-12-31 — breaking from `0.8.x`: the data-loss defects of the 2026-12-20 baseline audit and its second pass fixed (#551), with positions drawn in order and keyed locks for a condition on Postgres and Neon (ADR-0121, #570, #571), a full disk sync for a syncing SQLite store (ADR-0122) and a reused identity reported (SY-42, ADR-0124, #572), an oversized group sent alone (SY-41, ADR-0123, #565) and `MemoryEventStore` numbering after a restore (#573); the event log at schema version 4 on Postgres and Neon, checked by every store (#579); `worker` 0.10 (#556); a guard with an `after` not kept on ingest (#536); a build reading a range of wire versions (ADR-0125, #574); a rebuild in progress refused by the runner (#596); a fixture that never settles failed by the suite (CF-46, ADR-0126, #580); semver-checks against `0.8.0` fires six lints, all in the trace, which holds the rest as hand rows | — |
| — | **`1.0.0-rc.1`** | 14 | — | released 2027-01-01 — the candidate for `1.0.0`, tagged before the outside reader (the owner, 2027-01-01): a changed projection query stops the run (PS-42, ADR-0131, #597), a refused push stops only the push (#454), an edge passes over what its peer sent (ADR-0130, #603), a backup file (#557), a Durable Object projection store (#453); semver-checks against `0.9.0` fires no lint, and the trace holds the behaviour changes | #198 |
| 19a | [SQLite on `wasm32` — skeleton](phases/19-sqlite-on-wasm.md) | 15 | done | a skeleton building for `wasm32` in the gate, with a verdict on driver, storage and CI | #69 |
| 19b | [SQLite on `wasm32` — the adapter](phases/19-sqlite-on-wasm.md) | 17, 19a | done | both conformance suites green on `wasm32`, in the gate | #70 |
| 20 | [Documentation that teaches](phases/20-docs-that-teach.md) | 15 | in progress | the docs initiative's Definition of Done, re-observed from a clean checkout | #66 |
| 22 | [The documentation site](phases/22-docs-site.md) | 15 | in progress | the site deployed from `main`, with scraped examples in its API and its guide rendered from the gate-compiled `docs/` | #67 |
| 21 | [`1.0.0`](phases/21-one-point-oh.md) | 13, 14, 16, 17, 17b, 18, 20, 22 | not started | the promised crates at `1.0.0`, and the clause audit clean | #68 |

State is one of `not started`, `in progress`, `blocked`, `done`. Edit it in place.
A milestone row names a released version and the phase it waited on;
`cargo xtask lints` refuses a released version with no row here, and a milestone
whose prerequisites are not all `done`.

`Tracker` names the row's epic issue. `cargo xtask lints` requires a unique `#N` on
every live row that is not a milestone; a `done` or milestone row may carry `—`.
Every unticked box in a phase file outside its exit criteria leads with `#N · ` (or
`#N, #M · `); struck and ticked boxes are exempt. The lint reads files, never GitHub.

Rows are in the order the work is expected to run, not in number order: phases 13
and 14 were numbered before the decision window in front of them existed, and
renumbering them would break every citation that names them. Sync is inside
1.0, so phase 21 waits on 13 and 14 — see the [roadmap](roadmap.md#decisions-taken).

## Standing constraints

Carried from [`CLAUDE.md`](../CLAUDE.md), whose wording wins where the two differ.

1. **Never introduce `#[async_trait]`.** It injects `+ Send`, which makes the
   `wasm32` target impossible. Ports are defined once without a `Send` bound and
   `trait_variant` derives the `Send` flavour (ADR-0001, ADR-0008).
2. **Never put `serde` in `happenstance-core`'s default features.** Payloads are
   opaque `Bytes`. This binds the contract crate, not `happenstance`, whose job is
   encoding (ADR-0003, ADR-0006).
3. **`EventStore::read` returns the stream at the top level and is not `async`.**
   Two tests in `memory.rs` hold this and it takes both (ADR-0001, ADR-0008).
4. **Bind `EventStore`, not `SendEventStore`, in generic code**, and import only
   one of the two names per module.
5. **The MSRV is 1.97.1, and since `0.2.0` it is a promise** (ADR-0029,
   ADR-0037). Raising it needs a decision record, not a commit message.

And the rules that outrank the rest:

- **An adapter that has not run the conformance suite is not an adapter.** If a
  rule looks wrong, fix the rule and say why in the same change.
- **A rule no adapter can fail is decorative.** Name the wrong implementation it
  rejects before adding it.
- **A port whose adapters all share a shape is a port shaped like that shape.**
  The instrument portfolio (`RUNBOOK.md:799-846`) is that check.
