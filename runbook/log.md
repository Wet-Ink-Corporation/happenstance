# Session log

Newest first. One entry per session: the date, the commit it ended on (or
*uncommitted*), what moved, and what was verified — named, so a later reader can
tell a check that ran from one that was assumed. Detail belongs in the phase
file's own session log; this is the index across phases.

Entries before 2026-09-28 are in the per-phase session logs of the frozen
monolith, `RUNBOOK.md`, and in `git log`.

---

## 2027-01-01 — the last nine clauses before `1.0.0` frozen, for the owner to accept

*Committed on `claude/project-thread-ndupw8`.* ADR-0135 (#628): PS-40, PS-41, PS-42, CF-14, CF-17,
CF-34, CF-46, SY-41 and SY-42. Verified from CI run 53189720052's logs, store by store, and by building
the six wrong runners PS-41 and PS-42 name and nobody had written, each of which fails. No
`freeze-by-N` row is left, which was #192's open half. `v1.0.0-rc.1` was tagged by the owner and
published the same day, and checked from the registry. No exit criterion moved.

## 2027-01-01 — the `1.0.0-rc.1` release pull request

*Committed on `claude/project-thread-ndupw8`.* The changelog section dated, with a trace of every
break since `0.9.0`; the release table and the handover moved to the candidate. Phase 21's log has
the semver runs (#198), the release tooling (#195) and the clause audit (#192). No exit criterion
moved. What was verified is in the pull request.

## 2026-12-31 — `0.9.0` published, and the version moved to `1.0.0-rc.1`

*Committed on `claude/1.0.0-rc.1-version`.* The owner tagged `v0.9.0` on `e922d4b5` and the nine crates
are on crates.io. Verified from the registry: `scripts/stranger-install-smoke.sh`, all nine built in
one new project, and the event-store suite over the in-memory fixture. The owner then chose
`1.0.0-rc.1` as the next version. No exit criterion moved.

## 2026-12-31 — the `0.9.0` release pull request

*Committed on `claude/593-release-0-9-0`.* The changelog section dated and its summary corrected
for the Postgres and Neon migration, `SECURITY.md` and the release table moved to `0.9.0`, and the
handover rewritten. The breaking changes first held for the next release joined this one on the
owner's word: #574, #578, #580, #590 and #596. No exit criterion moved. Verified: a `cargo publish --dry-run` of the nine
crates, `cargo semver-checks` against `0.8.0`, and `scripts/release-notes.sh v0.9.0`.

## 2026-12-30 — housekeeping before new work

*Committed on `claude/project-thread-joyihg`, cut from `origin/main` at `79afa82`.* Issues #570 –
#582 filed from the 2026-12-20 baseline audit and a second pass over it, and labels brought back to
one status per open issue. The Postgres and Neon READMEs state the two open defects (#570, #571);
stale version and clause text corrected; `harness/workerd` moved off its npm advisories;
`HAPPENSTANCE_POSTGRES_URL` honoured by the Postgres crate's own integration tests; the
stranger-install smoke asks the registry for its version; the handover rewritten and the ledger's
next-free ADR corrected to 0122. No exit criterion moved. Verified: see the pull request.

## 2026-11-24 — `main` green, and the record current

*Committed on `claude/v1-main-green`, cut from `origin/main` at `a58384c1`.* The first leaf of
the v1 AFK run (#528). `url` bumped to 2.5.9 lock-only for RUSTSEC-2026-0592, in the root lockfile
and four under `experiments/`; the handover rewritten from the 2026-11-24 readiness audit; the
ledger's next-free ADR (0116) and PS-25's open-decision row (frozen by ADR-0102) corrected; and
phase 22's Work boxes for the closed #168, #174, #175 and #176 ticked. No exit criterion moved.
Verified: `cargo deny check advisories`, `spec-trace`, `lints`, `lint-kb`.

## 2026-11-20 — `0.8.0`, batch 10 closed out

*Committed on `claude/0.8.0-release`, cut from `origin/phase-21-prep` after #523.* The owner
accepted ADR-0111..0114 at every recommendation (#506), so phase 20 owns their follow-ups.
Merged into `phase-21-prep` this session: #506; #519 (#517's paced poll and changelog wrap,
and #148's session-log entry); #520 (ADR-0115, which freezes SY-40 on CI run 44344907519,
green on all five ingest adapters and Neon live among them); #521 (#100, CF-36 from thirteen
breaches to four, with E2E-61); #522 (#320, SY-2's authoring rule, E2E-62); and #523 (#480,
the `COMPACTION` declension). The release commit moves all nine crates, the pins, the seven
examples and eight lockfiles to `0.8.0`, completes the trace (H7, H8), adds the fixture
author's section to `docs/upgrading-to-0-8.md`, and updates SECURITY, the READMEs, the site
reference and CLAUDE.md's two stale counts. Verified: `cargo semver-checks check-release
--workspace --baseline-version 0.7.0 --release-type minor` (no lint), `spec-trace`, `lints`,
`lint-kb`; the live jobs ran on each merged PR.

## 2026-11-16 — `0.7.0`, retention and the adjudication hook (phase 14)

*Committed on `claude/project-thread-xxl8lr-070`, cut from `origin/phase-14` at `2c19afd1`,
with `origin/main` (#468, #470) merged in.* The merge's one conflict was `[Unreleased]`:
main's two entries (`examples/two-devices-one-seat`, the sync-a-device how-to) join phase
14's under Added. `[Unreleased]` becomes `[0.7.0] — 2026-11-16` under a summary that marks
it breaking from `0.6.x` with no wire or schema change. The breaking entries are labelled in
place, and a `0.7.0` trace follows the `0.6.0` one: six hand rows, no tool rows, since
cargo-semver-checks is not installed here. The trace records why the defaulted type
parameters (`Edge<R, A = Accept>` and five others), the new variants on
`#[non_exhaustive]` enums (`FailureClass::Reseed` among them) and the frozen clauses are not
breaks. All nine crates move to `0.7.0` with the workspace requirements, the sync-testkit's
pin, the testkit's recipe pins (`=0.7.0` and `"0.7"`) and the seven examples; `Cargo.lock`
and the benchmarks' and six experiments' lockfiles move only the path crates. Status and
install lines, the core README's rule count (100), SECURITY's table, the README's table and
roadmap, the site's cards and reference table, `docs/sync-a-device.md` and
`docs/choose-a-topology.md` (adjudication ships; pruning a syncing device is not yet safe,
#483, #484), the status row, phase 14's file (every box ticked) and the handover follow.

**Verified.** See the release commit's body.

---

## 2026-11-09 — `0.6.0`, sync over the network (phase 13)

*Committed on `claude/p13-release`, cut from `claude/p13-exit` at `48af8178`, with
`origin/main` (#456) and `claude/p13-exit`'s `353eea88` merged in.* `[Unreleased]` becomes
`[0.6.0] — 2026-11-09` under a summary that marks it breaking from `0.5.x`, in the
`## [X.Y.Z]` heading `scripts/release-notes.sh` reads. The breaking entries are labelled in
place (wire format 3, the sqlite, postgres and neon migrations, the postgres and neon
identity refusals, the testkit's `REOPEN`), and a `0.6.0` trace follows the `0.5.0` one:
eleven hand rows, no tool rows, since cargo-semver-checks is not installed here. The trace
records two non-breaks the brief asked about: `Stopped(StopCause)` changed before any
release carried the runner, and `IngestStore::store_id` became async and fallible in
`0.4.4`. All nine crates move to `0.6.0` with the workspace requirements, the sync-testkit's
pin, the testkit's recipe pins (`=0.6.0` and `"0.6"`) and the six examples; `Cargo.lock`
and the benchmarks', `apply-shape`'s and `polling-cost`'s lockfiles move only the path
crates. Status and install lines, the README's rule counts (123; projection 19), the
adapter READMEs' stale "the runner is unfinished" sentences, SECURITY's table, the site's
roadmap card and reference table, the `0.6.0` status row and the handover follow. No
upgrade guide: see the handover.

**Verified.** See the release commit's body.

---

## 2026-11-09 — phase 13 closes: the exit reconciliation (#64)

*Committed on `claude/p13-exit`, cut from `origin/phase-13` at `a4a25ab4`.* Docs only. The
phase file's last boxes are ticked on evidence in the tree — #108, #111, #113, #114, #116,
#117 and four exit criteria — and the status row reads `done`, pending `phase-13` → `main`
and the `0.6.0` tag. The specification is reconciled line-neutrally (§1.6's `SyncPeer` row,
§1.3, §1.5, §1.7, §5's preamble, SY-6's narrative). README, both sync crates' READMEs and
crate roots, the site's reference table and roadmap card say what phase 13 built and that
it is unreleased; one `[Unreleased]` entry repoints SY-7's hook to #450. `CLAUDE.md`'s
stale lines are proposed, not edited, in `/mnt/project-files/notes/0.6.0-claude-md-proposal.md`.
Detail, and what is left for the owner, in [phase 13's session log](phases/13-sync.md).

**Verified.** `cargo xtask spec-trace`, `lints`, `lint-kb`, `lint-constitution`,
`narrative`, `lint-pages`, and `cargo doc` of both sync crates with `-D warnings`. Not run:
the gate's test steps (no code changed) and `cargo xtask site` (no zola here).

---

## 2026-11-08 — `0.5.1`, documentation and tooling

*Committed on `claude/project-thread-m9xoqd`, cut from `origin/main` at `301d8213`.*
Nine PRs merged first, one per issue: #405 (#396) and #412, the testkit's rustdoc under
default features and a gate step for it; #407 (#381); #408 (#389); #410 (#398); #411 (#397);
#413 (#401); #414 (#409); #415 (#400, `pass-002` and `pass-003`). Then `[Unreleased]`
becomes `[0.5.1] — 2026-11-08` with a summary and #409's entry, all nine crates move to
`0.5.1` with the workspace requirements, the sync-testkit's pin, the testkit's recipe pin
and the examples, and `Cargo.lock` moves only the workspace members. Status lines,
SECURITY's table, the status row and the handover follow.

**Verified.** See the release PR body.

---

## 2026-11-07 — `0.5.0`, the typed runner leaves its gate

*Committed on `claude/project-thread-u1dtdj-050`, cut from `origin/phase-18` at `0f0e3c3`.*
D9 (the owner, AFK batch 9): `0.5.0` at phase 18's exit, with no `0.4.7`. `[Unreleased]`
becomes `[0.5.0] — 2026-11-07`, under a summary that marks it breaking from `0.4.x`. The
crate versions, the workspace requirements, `happenstance-sync-testkit`'s pin on
`happenstance-testkit`, the testkit's recipe pin and the examples were already at `0.5.0`
(#375), so the release moves only text. The per-PR entries are kept; the fan-out entry's
ADR-0101 now reads accepted. A `0.5.0` trace follows the `0.4.0` one: ten hand rows (H1 is
#132's row for the removed feature) and no tool rows, since cargo-semver-checks passes over
`unstable-*` features. Install and status lines move to `0.5.0` and `"0.5"` in the root,
core, sqlite, postgres, neon and cloudflare READMEs, and the README's counts follow the
suite (122 rules, 97 in the event-store family). README, SECURITY and the site's roadmap card
say the runner is shipped and covered by semver. SECURITY marks `0.4.6` superseded. The
`0.3` → `0.4` guide had set a convention, so `docs/upgrading-to-0-5.md` follows it, one
section per trace row with three compiled fences, and is registered in the narrative harness,
the site's reading order and `docs/README.md`. The status table gains the `0.5.0` row. The
owner merges this PR into `phase-18`, then #403, then tags.

**Protected, not edited.** `CLAUDE.md:440-443` still says `unstable-projection` gates the
runner, and `.github/ISSUE_TEMPLATE/bug_report.yml:32-33` still calls it exempt from semver.

**Verified.** See the release PR body for the gate and the lint steps. `cargo-semver-checks`
is not installed here and did not run. The CI job cannot stand in for it, since its registry
step passes no `--release-type`; the owner runs `cargo semver-checks check-release --workspace
--baseline-version 0.4.6 --release-type minor` before tagging.

---

## 2026-11-07 — phase 18's clauses frozen; phase 18 closes (#127)

*Committed on `claude/project-thread-u1dtdj-127`, cut from `origin/phase-18` at `890c91a`.*
[ADR-0102](../.kb/decisions/0102-phase-18s-clauses-are-frozen.md), accepted on the owner's
"As recommended" (Q1–Q8, 2026-11-07 06:32Z), freezes PS-16, PS-18, PS-25, PS-27, PS-30, PS-38,
SY-21 and CF-43. ADR-0101 is accepted. PS-9's and PS-24's evidence is repaired under unchanged
MUSTs, PS-16's TRUNCATE caveat is corrected, and the three tripwires turn round. The status row
reads `done`. Detail in [phase 18's session log](phases/18-typed-runner.md).

**Verified.** The temper gate against `origin/phase-18` (GREEN); `cargo xtask ci --fast`
("all required checks passed", 5 optional steps not run); `cargo xtask spec-trace`, `lints`,
`lint-constitution`, `proof-artefact`, and `lint-kb` against `origin/phase-18`; each tripwire
red against its old marker, then green. Not run: `cargo xtask site` (no zola here).

## 2026-11-06 — the savepoint caveat on a live batch (#103)

*Committed on `claude/project-thread-u1dtdj-103`, stacked on #388, #391 and #393 and
merged with `origin/phase-18` (#142, #129) in a commit of its own.* `Policy::Skip`'s
rustdoc says it is not universal: over a batch that is a live transaction, a statement
the server refuses aborts it, and only a savepoint `apply` itself sets recovers the
batch for `on_error`'s record. `on_error`'s page states the limit, line-neutrally.
`LivePostgresBatch` gains no helper (O1(a)); PS-9's text is untouched, and its "has not
been run" is left for #127 (O2(b)). Detail in
[phase 18's session log](phases/18-typed-runner.md).

**Verified.** The temper gate against `origin/phase-18` on the merge commit and on the
head; the live run, `cargo test -p happenstance-postgres --all-features --test
live_projection -- --ignored --test-threads=1`, against PostgreSQL 17.10: `test result:
ok. 28 passed; 0 failed`; `cargo xtask lints`, `spec-trace`, `lint-constitution`,
`proof-artefact`, and `lint-kb` against `origin/phase-18`; `git diff --numstat` shows
`runner.rs`, `live_projection_store.rs` and `SPECIFICATION.md` line-neutral.

## 2026-11-02 — `Projection::apply` is `async` (#98, #135, #138)

*Committed on `claude/project-thread-u1dtdj-98`, based on `phase-18`.* ADR-0074
decisions 1–4 are built behind `unstable-projection`: `apply` is `async` and handed a
`Delivered<E>` with `id()` and no arrival position, `SendProjection` is derived with
`trait_variant` (now a direct dependency of `happenstance`, under the workspace
caret), and the twelve impls and one doctest in the tree are rewritten. The error
type is unchanged; #99 owns it. `happenstance-postgres`'s passages saying `apply` is
synchronous are #142's, and SY-21's freeze is #127's. Detail in
[phase 18's session log](phases/18-typed-runner.md).

**Verified.** The temper gate, `cargo xtask lints`, `spec-trace`, `lint-kb` against
`ac02857`, and `cargo check -p happenstance` for `wasm32-unknown-unknown` with
`unstable-projection`; `benchmarks/` checked and `experiments/polling-cost` tested
from their own workspaces.

## 2026-11-02 — `0.4.6`, Cloudflare's tags-per-call ceiling

*Committed on `claude/project-thread-uikw3l-046`.* `[Unreleased]` becomes
`[0.4.6] — 2026-11-02`, and all nine crates move to `0.4.6`, with the workspace
requirements, `happenstance-sync-testkit`'s on `happenstance-testkit`, the testkit's
recipe pin and the six examples raised to match. It ships #356's ceiling (PRs #367
and #372): `StoreLimit::TagsPerBatch`, `MIN_SUPPORTED_TAGS_PER_BATCH`,
`Fixture::MAX_TAGS_PER_BATCH` and the `Split` arm in `happenstance-sync`, with
`happenstance-cloudflare` refusing a call over 262,144 tags in total, a narrowing of
published behaviour as ADR-0093's was; and #338's `Fixture::settle_frontier` (CF-42,
ADR-0099, PR #363). PRs #364, #365 and #371 touched CI, the harness and `xtask` only
and carry no entry; PR #373 accepted ADR-0100 and is `.kb` only. The
status table gains the `0.4.6` row; the owner merges the PR and tags its merge commit.

**Verified.** `cargo xtask lints`, `spec-trace`, `lint-kb` against `0c257a8`,
`package-check` and the temper gate locally; `cargo-semver-checks` is not installed
here, so the release PR's `semver compatibility` job runs it against the published
`0.4.5`.

---

## 2026-10-31 — `0.4.5`, a caller-configured SQLite store

*Committed on `claude/project-thread-iqwt3o`.* `[Unreleased]` becomes
`[0.4.5] — 2026-10-31`, and all nine crates move to `0.4.5`, with the workspace
requirements, `happenstance-sync-testkit`'s on `happenstance-testkit`, the testkit's
recipe pin and the six examples raised to match. It ships #359 (PR #361), the one
gap left in Redkiln Core's ingest brief after `0.4.4`: `SqliteEventStore::open_on`
and `remint_identity_on` on a connection the caller configured, with no pragma set,
and an all-skip ingest that rolls back rather than advancing `AUTOINCREMENT`. The
status table gains the `0.4.5` row; the owner merges the PR and tags its merge commit.

**Verified.** `cargo xtask lints` and the temper gate locally; the release PR's
`semver compatibility` job runs `cargo semver-checks` against the published `0.4.4`.

---

## 2026-10-31 — `0.4.4`, the sync crates' first release

*Committed on `claude/project-thread-uikw3l-release-0.4.4`.* `[Unreleased]` becomes
`[0.4.4] — 2026-10-31`, and all nine crates move to `0.4.4`, with the workspace
requirements on `happenstance-core`, `happenstance` and `happenstance-sync`, and
`happenstance-sync-testkit`'s on `happenstance-testkit`, raised to match. It is the
first release of `happenstance-sync` and `happenstance-sync-testkit` (#108 part E), so
the ingest port ships behind each adapter's `sync` feature. Three entries that had
come back into `[Unreleased]` from `[0.4.3]` (`remint_identity`, the per-append
`StoreId` read, and the restart evidence) are dropped from the new section, and the
CHANGELOG gains the `[0.4.3]` and `[0.4.4]` compare links. The status table gains the
`0.4.4` row; the owner sets up trusted publishing for the two sync crates, merges the
PR and tags its merge commit.

**Verified.** The release PR's `semver compatibility` job (against `0.4.3`) and the
gate were green on all three platforms. The owner set up trusted publishing for the
two sync crates and pushed `v0.4.4` at `5487546`; `release.yml` published all nine, and
docs.rs built every one.

---

## 2026-10-14 — `0.4.3`, `remint_identity` for Cloudflare

*Committed on `claude/project-thread-xp895l-release-043`, on `ab1066c`.* `[Unreleased]`
becomes `[0.4.3] — 2026-10-14`, and all seven crates move to `0.4.3`, with the workspace
requirement on `happenstance-core` and `happenstance` raised to match. It exists so
Letterpress gets `CloudflareEventStore::remint_identity` (#262 item 3, PR #297), with
the per-append `StoreId` read that came with it and the `workerd` evidence across a
real restart and an idle eviction (#262 items 1 and 2, PRs #303 and #304). The status
table gains the `0.4.3` row; the owner merges the PR and tags its merge commit.

**Verified.** `cargo semver-checks` (0.51.0) against `0.4.2`, with `--release-type
minor` because 0.51 maps a `0.y.z` bump to its minor level, finds nothing in any of the
seven crates. `cargo update --workspace` moved only the workspace members in
`Cargo.lock`. The README rule counts (121, and 96 in the event-store family) still
match the testkit, which did not change since `0.4.2`.

---

## 2026-10-14 — ADR-0027, whole-log replication and the merge rule (#106)

*Committed on `claude/project-thread-95afyv-106`.* Phase 13's second ADR, on the owner's
calls of 2026-10-14: `wi-53c544` (whole-log at 1.0) and `wi-0fbcac` (SY-7, SY-10, SY-14 and
SY-23 ratified with three edits), both option A. SY-27 and SY-28 move from `[DEFERRED]` to
`[PROVISIONAL]`; SY-29 is renewed past 1.0 against the first scoped-replication proposal;
SY-10's rationale becomes adjudication, SY-14's bound one ingest round trip per pulled batch,
and SY-23 gains its not-fair, not-temporal caveat. No marker moved to `[FROZEN]`. #122 leaves
the 1.0 path, and the phase 13/14 sequencing hazard is dissolved. Both ledger atoms move from
intake to `.kb/decisions/`. Specification line citations in prose files are repointed.

**Verified.** `cargo xtask spec-trace` (with `--write` for §7.1–§7.2), `cargo xtask lint-kb`,
`cargo xtask lints` and `cargo xtask lint-constitution` pass. The full `cargo xtask ci` was not
run locally; CI runs it.

---

## 2026-10-14 — ADR-0026, what a sync peer is (#105, #119)

*Committed on `claude/project-thread-95afyv-105`.* Phase 13's first ADR. It records SY-1 – SY-17
as settled, cites ADR-0073 for the published half, and makes the owner's one new call
(`wi-cbaec7`, option A): a `SyncPeer` error states its failure class, `Transient`, `Split`,
`Park` or `Stop`, through a bound on the associated `Error`. That is minted as SY-36
`[PROVISIONAL]`, with a `freeze-by-13` disposition, until #243 lands
`every_refusal_states_its_class` and its single-class mutant. LiveStore's single total order with
client rebase is cited as the rejected design. The envelope section renews WF-1 past 1.0 against
a bridge to a UmaDB server's `umadb.proto` service (#119). The `wi-cbaec7` atom moved from intake
into `.kb/decisions/`, and the decision map, ledgers and phase file followed. Shifted CF-34
citations were repointed in markdown. Five Rust comments still cite CF-34's old line, and this
change could not edit them.

**Verified.** `cargo xtask spec-trace`, `lint-kb`, `lints`, `lint-constitution` and
`cargo fmt --check` pass. The full `cargo xtask ci` was not run locally; CI runs it.

---

## 2026-10-14 — phase 13's names claimed, and its owner calls answered

*Committed on `claude/project-thread-95afyv`, on `a69ded4`.* The owner claimed
`happenstance-sync` and `happenstance-sync-testkit` on crates.io at `0.0.0`, from
`cargo xtask reserve` (#102). The owner also answered what ADR-0026 (#105) and
ADR-0027 (#106) needed: `SyncPeer::Error` is classified (`wi-cbaec7`), replication
is whole-log at 1.0 (`wi-53c544`), and SY-7, SY-10, SY-14 and SY-23 are ratified
with three edits (`wi-0fbcac`). The ADRs are written in their own PRs.

**Verified.** The registry API for both crates: owner `Ryan-Britton`, `MIT OR
Apache-2.0`, README present, `rust-version` 1.85, not yanked. `cargo xtask lints`
passes. No code changed.

---

## 2026-10-13 — `0.4.2`, phase 17b's release

*Committed on `release-0.4.2`, on `0032d2e`.* `[Unreleased]` becomes
`[0.4.2] — 2026-10-13`, and all seven crates move to `0.4.2`, with the workspace
requirement on `happenstance-core` and `happenstance` raised to match: the adapters
use core items added since `0.4.1` (`StoreLimit::MetadataLen`,
`after_every_guard_opt`), and the minimal-versions job's published-release leg was red
for that reason. It carries phase 17b's additive half: `QueryItem::of` (#83), VT-30
frozen and `after` deprecated (#85, ADR-0096), ES-7 frozen with the derivation
contract and the `floating-deps` job (#88, ADR-0092), `StoreLimit::MetadataLen` and
Cloudflare's 512 KiB metadata ceiling (#92, ADR-0093), the typed-layer open questions
closed by record (#93, ADR-0090, ADR-0091), PS-39 frozen on a live Neon run (#81,
ADR-0094) and `contains_event_id` meaning held (#109, ADR-0095), with the spec
reconciled (#95, PR #295). Phase 17b's exit boxes are ticked and it reads `done`.

**Verified.** The `floating-deps` job was watched red (run 38329295330, `E0277` in
`derivation.rs`) and then green (run 38330909804), both on `484a1bf`.
`cargo semver-checks` (0.51.0) against `0.4.1`, with `--release-type minor` because
0.51 maps a `0.y.z` bump to its minor level, reports only the deliberate `after` /
`after_opt` deprecation. `cargo check --workspace --all-features`, `cargo xtask
lints`, `spec-trace`, `lint-constitution`, `lint-kb` and `cargo fmt --check` pass.
The full `cargo xtask ci` was not run locally; CI runs it.

---

## 2026-10-12 — `0.4.1`, a patch release in phase 17b

*Committed on `claude/project-thread-88m3wc-041`, on `0f87192`.* `[Unreleased]` becomes
`[0.4.1] — 2026-10-12`, and all seven crates move to `0.4.1`. It carries the SQLite
WAL-conversion fix (#238, PR #265), six dependency floors that a minimal resolve
builds (#90, PR #268), VT-14's freeze (#86), and README MSRV sections (#201). The
live Postgres job now also runs `tests/live_projection.rs` (#77, PR #267), which
changes CI only. Phase 17b moves to `in progress`. Its one-way items (#83, #85,
#88, #92, #93) wait on the owner, so the phase stays open.

**Verified.** `cargo semver-checks check-release --workspace --baseline-version
0.4.0 --release-type patch` (0.51.0) on `0f87192` reports "no semver update
required" for all seven crates (#95's first criterion). `cargo xtask lints`,
`spec-trace` and `lint-kb` pass. The full `cargo xtask ci` was not run locally;
CI runs it.

---

## 2026-10-11 — `0.4.0`, the release PR (#96)

*Committed on `claude/project-thread-88m3wc`, on `97f0f36`.* Phase 17 closes.

`[Unreleased]` becomes `[0.4.0] — 2026-10-11`. The trace table drops "draft".
`cargo semver-checks check-release --workspace --baseline-version 0.3.2
--release-type minor` (0.51.0) was re-run on `97f0f36`. It reported eight lints
on three crates, each one already a T row, and none on the other four. H13 adds
`a_busy_append_left_nothing_behind` as a hand row, the ES-43 twin of H10, as raised
in #222. Install and status lines move to `0.4.0`, and the status table gains the
`0.4.0` row, with phase 17 marked `done`.

**Verified.** `cargo xtask lints`, `spec-trace`, `lint-kb`, and the semver run above.
The full `cargo xtask ci` was not run locally. CI runs it.

---

## 2026-10-11 — `ProbeThenWriteStore` is test-only (#78)

*Committed on `claude/project-thread-o4ctcu-78`, on `40b80ac`.* Phase 17.

`happenstance-neon` stops exporting its lost-update store, as `wi-17ec03` decided: the
type, `probe_request` and `decode_probe_response` are `#[cfg(test)]` and private, and
the root re-export is gone. Two `compile_fail` doctests and a compiling control pin
both paths shut. `cargo semver-checks` (0.51.0) reports `struct_missing` for both
paths, and that is trace row T8. BREAKING on `happenstance-neon`, for `0.4.0`.

**Verified.** The temper gate, `cargo test -p happenstance-neon --all-features`,
`cargo xtask wasm`, `lints`, `lint-constitution`, `spec-trace`, `lint-kb`. The full
`cargo xtask ci` was not run.

---

## 2026-10-11 — how #78 lands, and ES-41's reading

*Committed on `claude/project-thread-xhz9ob`, on `6a8cc2e`.* Phase 17.

The owner took both recommendations from a Weigh-In brief. #78: `ProbeThenWriteStore` becomes
test-only (`wi-17ec03`). Its only callers are two compile-shape unit tests in its own file, and
moving it to the testkit is impossible because neon dev-depends on the testkit. #109: ES-41's
`contains_event_id` means held, not visible (`wi-33ab08`). That is today's Postgres and Neon
answer, and it agrees with the append condition and with VT-8's dedup on ingest. #109 is
relabelled `semver:additive`. #84 was already answered by `wi-f267f3`. Both atoms are filed into
`.kb/decisions/` with a decision-map section.

**Verified.** `cargo xtask lints` and `cargo xtask lint-kb`. No Rust changed.

---

## 2026-10-10 — the owner's list, worked through

*Committed on `feature/friendly-wright-9lsxua`, on `1fe405a`.* Phase 17.

The owner deleted the 49 merged branches; only `main` remains (#74). They re-added the live Neon
check to the `Protect main` ruleset (#75). The dependency-links script reported all 155 links
already present, so the handover's line asking for it was stale. The 21 Weigh-In atoms staged in
`.kb/_intake/decisions/` are filed into `.kb/decisions/` with a decision-map section, and
`wi-0f1291` is superseded by `wi-6ae424` (#76). The owner reconfirmed `wi-052920`: no `0.3.3`, and #80 is closed as not planned.

**Verified.** `git ls-remote --heads origin`; the script's output as the owner pasted it;
`cargo xtask lints` and `cargo xtask lint-kb`. The ruleset change rests on the owner's word: no
agent tool here reads rulesets.

---

## 2026-10-10 — housekeeping before the `0.4.0` release

*Committed on `feature/friendly-wright-9lsxua`, on `f25fa10`.* Phase 17.

The handover is rewritten for `f25fa10`. PRs #60 and #215, which made GitHub
Issues the tracker, are recorded. The two stale untracked-file lines are
corrected (#161). The SY-18 ledger row's citation is repointed to
`phases/13-sync.md:139-148` (#72). The 48 merged branches on the remote were
checked against their PRs' heads. The delete was refused to the agent, so it
waits on the owner (#74).

The owner then decided (`wi-f267f3`) that #89 and #78 both land before `0.4.0`,
and the handover's next action says so. The deployed `workerd` leg went red on
this PR with Cloudflare's error 1104, "Script not found", while the fresh Worker
was still propagating. `platform-miss.mjs` now retries it, pinned by
`test/platform-miss.test.ts`.

**Verified.** `cargo xtask lints`. `npx vitest run test/platform-miss.test.ts`: 7
pass, and the new case fails with the matcher removed. No Rust changed, so the gate
was not run.

---

## 2026-10-08 — the owner's decisions enacted; phase 17's exit pass is green

*Committed on `lane/p17-exit-pass`, on `527dc08`.* Phase 17.

Nine PRs merged: #53, #43, #55, #44, #45, #48, #51, #57 and #58. They carry
ADR-0081, 0083, 0084, 0086 and 0087 accepted, the ES-11 fence on `main`, ES-11
and ES-12 frozen, and the racing mutants made deterministic. `cargo xtask ci` on
`527dc08` passes. Every phase 17 exit criterion but the `0.4.0` release is met.

**Verified.** The full `cargo xtask ci` on `527dc08`. Optional steps whose tools
are absent were skipped: `cargo hack`, `cargo deny`, nightly docs.rs.

---

## 2026-10-07 — `ProjectionId` is validated (ADR-0082)

*Committed on `lane/p17-projection-id`, on `151f5c8`.* Phase 17, lane L10. PR open.

PR #52 merged as `151f5c8`. `ProjectionId::new` is fallible and refuses VT-14's set,
more than 255 bytes and the `happenstance/` and `sync/` prefixes; `sync_watermark`
builds the only `sync/` id. BREAKING on `happenstance-core` and `happenstance`. Open
for one H-05 approval: `#[expect(clippy::panic)]` on `from_static`.

**Verified.** The temper gate on the merged tree, `spec-trace`, `lints`, `lint-kb`,
PS-39 on memory, SQLite and live Postgres. The full `cargo xtask ci` was not run.

---

## 2026-10-07 — the `0.4.0` trace table, drafted

*Committed on `lane/p17-trace-table`, on `4278816`.* Phase 17.

`cargo semver-checks` against `0.3.2` (`--release-type minor`) reports six breaks
in three crates. Each one, and seven hand rows the tool cannot see, is traced to its
decision in `CHANGELOG.md`'s `[Unreleased]`. Four pending records are named. Not
released.

**Verified.** The tool run itself, `spec-trace`, `lints`, `lint-kb`. The full
`cargo xtask ci` was not run.

---

## 2026-10-07 — ES-11's fence works on Neon; ADR-0087 proposed (L8)

*Committed on `lane/p17-adr-0087-es11`, on `4278816`.* Phase 17, lane L8. PR open.

PR #49 merged as `4278816`. The spike (draft #50, never merged) fences an append
behind its transport's earlier reads. On the live endpoint: baseline 172 red of
1,500, fence 0 of 1,500, both racing rules green in three attempts, under a rule
written before the first counted run. ADR-0087 supersedes ADR-0061 on acceptance;
landing the fence breaks `SqlTransport` and is the owner's call.

**Verified.** `spec-trace`, `lints`, `lint-kb`, the tally regenerated from the
committed rows. The full `cargo xtask ci` was not run.

---

## 2026-10-07 — Neon's `push` narrowed (N2)

*Committed on `lane/p17-neon-push`, on `12540a7`.* Phase 17.

PR #47 merged as `12540a7`. `NeonWriteBatch::push` takes `&'static str` and its
values; a computed statement goes through `push_raw_sql`; `statements` is private
behind `statements()`. BREAKING on `happenstance-neon`, for `0.4.0`, by the owner's
default.

**Verified.** The temper gate, `happenstance-neon`'s tests and `compile_fail`
doctests, `spec-trace`, `lints`, `lint-kb`, `lint-constitution`, `cargo xtask wasm`
(Node 24). The full `cargo xtask ci` was not run.

---

## 2026-10-07 — ADR-0022 §9 reproduced; remedy B proposed (ADR-0081)

*Committed on `lane/p17-runtime-seam`, on `3462bf8`.* Phase 17, lane L9. PR open.

A store outliving the runtime it was built in reported `Worker(JoinError::Cancelled)`
on `happenstance-sqlite` and `happenstance-postgres`. The stores now prefer the
executing runtime; a behaviour change on two published crates, so ADR-0081 is
`proposed` and the PR waits for the owner. The Postgres pool strand is not fixed and
is documented.

**Verified.** The temper gate, both crates' `runtime_seam` tests (Postgres live),
Postgres conformance 108/108, `spec-trace`, `lints`, `lint-constitution`, `lint-kb`.
The full `cargo xtask ci` was not run.

---

## 2026-10-07 — the deployed `workerd` leg retries a Durable Object reset

*Committed on `lane/p17-workerd-reset`, on `3462bf8`.* Phase 17.

PR #46 merged as `3462bf8`. Cloudflare's `500 Durable Object reset because its code
was updated.` failed one rule on #44 and on #46; the deployed leg now retries it
once on a fresh object, as it already did `Worker not found.`

**Verified.** vitest on `test/platform-miss.test.ts` (red 1 of 6, then 6 of 6),
`spec-trace`, `lints` and `lint-kb`. No Rust changed; the full `cargo xtask ci` was
not run.

---

## 2026-10-07 — ES-17 frozen on `&[Event]` (ADR-0080)

*Committed on `lane/p17-es17`, on `6235224`.* Phase 17, lane L7.

The measurement is committed under `experiments/append-batch-ownership/`; its
pre-declared rule fired in none of nine cells, so `append` keeps its borrowed batch
and ES-17 is `[FROZEN]`. Three `proposed` records went up for the owner as #43, #44
and #45.

**Verified.** The experiment's own checks, `spec-trace`, `lints` and `lint-kb`. The
workspace gate is unaffected (nothing outside `experiments/` and the records
changed). The full `cargo xtask ci` was not run.

---

## 2026-10-07 — the guard-plan assertion (ADR-0068)

*Committed on `lane/p17-guard-plan`, on `4fbfefa`.* Phase 17.

`happenstance-sqlite` asserts the multi-tag append-condition guard plans no `LIST
SUBQUERY` on the bundled SQLite, over the exact statements `append` runs, with two
standing mutants. ADR-0068's falsifier did not fire; the exit criterion is ticked.

**Verified.** The temper gate, `spec-trace`, `lints`, `lint-constitution` and
`lint-kb`. The full `cargo xtask ci` was not run.

---

## 2026-10-07 — vacuity control, and PR #33's follow-up

*Committed on `lane/p17-affected-followup`, on `896d48c`.* Phase 17.

An unattended session. The `workerd` vacuity control ran on draft PR #40 and went
red by name on both legs (run 37570009097); closed unmerged. `declared_excludes`
now matches its whole key and fails closed (`wi-13bd3b`, `wi-9e72a4`).

**Verified.** The temper gate, `cargo test -p xtask`, xtask clippy, `spec-trace`,
`lints` and `lint-kb`. The full `cargo xtask ci` was not run for this change.

---

## 2026-10-06 — status-quo audit

*Committed on `feature/intelligent-mendel-uef6ou`, on `1f92d08`.*
No phase moved.

A read-only audit compared the tree with the vision, the roadmap and ADR-0066. It is
recorded as [`status-audit-2026-10-06.md`](../references/evaluation/status-audit-2026-10-06.md),
together with an executive summary and its evidence. It decides nothing. No status
row, exit box or ledger row changes. Its recommendations are the owner's to adopt:
merge #35, enable Pages, decide whether sync stays inside 1.0 (D-1), recruit outside
readers, and timebox the ES-11 spike.

**Verified.** `cargo xtask ci` ran in a detached worktree at `1f92d08` with
`HS_KB_BASE=origin/main`, because the clone is shallow. All checks passed:
2,965 tests passed, 0 failed and 288 were ignored. The live-database suites were
among the ignored tests, and their CI results were read instead. `cargo hack`,
`cargo deny` and nightly were absent, so those steps skipped. This handover was not
rewritten, and it is stale: it still describes #34 as unmerged.

---

## 2026-09-30 — happenstance-ladybug retired

*Uncommitted at writing; `lane/p17-retire-ladybug`.*
Phase 17.

The owner abandoned `happenstance-ladybug` (`wi-630032`). ADR-0078 excludes it from
the workspace and keeps the directory as a frozen record, because its files are cited
by line. `lbug` left `Cargo.lock`, and the gate's Ladybug steps and CI job are gone.

**Verified.** See phase 17's session log.

---

## 2026-09-30 — `AppendError::Busy`: a busy store is not a broken one

*Uncommitted at writing; `lane/p17-busy`.*
Phase 17, lane L5.

ADR-0077 promises `AppendError::Busy` at 1.0, and `happenstance`'s commit loop
retries it inside `Retry`. ES-43 is `[FROZEN]`, and its rule,
`a_busy_append_left_nothing_behind`, has a mutant. Five concurrency rules accept
`Busy` under structural floors. SQLite, Postgres and Neon report `Busy` only where
nothing was written, and Cloudflare documents that it never does. ES-6's payload
prose is written.

**Verified.** See phase 17's session log. Neon's live half is CI's.

---

## 2026-09-30 — the first breaking PR: 0.4.0 manifests, and the emitters made public

*Uncommitted at writing; `lane/p17-surface-renames`.*
Phase 17, lane L4.

The workspace and testkit now read `0.4.0`. The lane:
- executes ADR-0057;
- removes `happenstance-core`'s empty `unstable-projection`;
- moves `naive-arm` to a rustc cfg;
- renames CF-23's ten emitters to `emit_*` as public API (ADR-0076, CF-41 frozen).

Breaks the semver tool cannot see are recorded for the release's hand rows.

**Verified.** See phase 17's session log.

---

## 2026-09-30 — the apply record and the projection port's 1.0 clauses

*Uncommitted at writing; `lane/p17-apply-record`.*
Phase 17, lane L3.

ADR-0074 decides the typed layer's `apply`: async, handed a position-free
`Delivered<E>` and a batch to issue statements through, on `experiments/apply-shape`.
ADR-0075 settles the port's remaining 1.0 clauses. PS-9, PS-11, PS-15, PS-23 and
PS-24 are frozen. PS-15 was narrowed to `commit` and `reset` by the owner's
ruling (`wi-ff17f4`), after a walkthrough of the options.

**Verified.** See phase 17's session log.

---

## 2026-09-29 — phase 22 opened: the documentation site

*Uncommitted, on `lane/docs-site`, in a worktree beside the phase-16 work.*
Phase 22.

The owner widened HS-I0007's scope to a branded site on GitHub Pages and settled
four things with it: `docs/` stays as the checked source, Zola builds the site,
scraped examples go on the site's API build only, and the work is tracked as its
own phase. Built:
- `site/`;
- `cargo xtask site`;
- `pages.yml`;
- scraping opt-ins on the seven examples.

Verified, by name:
- `cargo xtask affected --base origin/main` exit 0, and `cargo xtask lints` exit 0;
- a nightly build with *Examples found in repository* on
  `happenstance::read_decision_model`;
- the site seen in a browser, in both themes and at 375 px.

Withdrawn after building: the rustdoc logo attribute, which moved lines
`standards/rust/` cites by number. Not done: the new how-to pages and the
prior-model page, which waits on the owner. The handover is not rewritten here,
because it is `main`'s and phase 16's lane is writing it; this lane's state is
in [`phases/22-docs-site.md`](phases/22-docs-site.md).

---

## 2026-09-29 — ADR-0028: what a store may forget, decided as a refusal

*Uncommitted at writing; `lane/p17-provided-method-spike`.*
Phase 17, lane L2.

A compile spike showed a default-bodied method is additive on a `trait_variant`
port: `cargo-semver-checks` is clean against `0.3.2`, and a required-method
control is flagged major. On that evidence ADR-0028 keeps deletion outside the
port through 1.x, and reserves a report defaulting to `Unknown` as a later
additive method. ES-41 and PS-22 are frozen. `experiments/apply-shape` shows an
async `apply` with a batch handle working against a live Postgres, and it feeds
L3's record.

**Verified.** See phase 17's session log.

---

## 2026-09-29 — VT-10 frozen: the foreign-identity write path is the adapter's

*Uncommitted at writing; `lane/p17-foreign-identity`.*
Phase 17, lane L1.

ADR-0073 answers ADR-0026's published half. `happenstance-core` needs no write
path that preserves a foreign `EventId`: SQLite's own `write_batch` takes one,
and VT-10's falsifier did not fire on its named instrument. The spike is
`#[cfg(test)]` because `happenstance-sync` is unpublished. Neon's single-statement
ingest is structural evidence for SY-14. `happenstance-sync`'s placeholder
identity types are gone. Spec citations the edits shifted were repointed across
the tree.

**Verified.** See phase 17's session log.

---

## 2026-09-29 — phase 17 opens, split at its release

*Uncommitted at writing; `lane/p17-kickoff`.*
Phase 17.

The handover asked for a re-estimate at the start of phase 17. A read-only
research pass, one reader per cluster of work items and a sequencing synthesis,
put the phase at about 275 hours against its 5–8 days. The owner split it
(ADR-0072): phase 17 keeps what breaks or changes behaviour on a published crate,
plus the `workerd` job, and ends at `0.4.0`. A new phase, 17b, takes the additive
items, and phase 21 waits on it. VT-14, VT-30 and ES-7 moved to `freeze-by-17b`.
The status table, roadmap and ledgers carry the split. The owner also chose to
spike ES-11's fence on Neon, and to promise `AppendError::Busy`.

**Verified.** See phase 17's session log.

---

## 2026-09-29 — phase 16 is done: what 1.0 promises

*Merged as PR #24, squash `230065f`.*
Phase 16.

ADR-0066 is the 1.0 charter: nine crates by name, `happenstance-ladybug`
outside; versions released in lockstep at `1.0.0` and independent after; a
`workerd` sibling job before 1.0; the rc soak, supported versions and a licence
promise. Five sibling records settle what it needed first: ADR-0067 (MSRV after
1.0), ADR-0068 (ADR-0022 §§8, 16), ADR-0069 (a total `QueryItem` constructor),
ADR-0070 (the runner's `Chunk`) and ADR-0071 (ES-10 stays global). Seven owner
decisions are Weigh-In atoms, `wi-2798d5`, `wi-d61f21`, `wi-8e5bd4`,
`wi-460397`, `wi-1408e8`, `wi-cbc941` and `wi-7899af`.

Every non-frozen clause has one row in `ledgers.md`'s *The 1.0 dispositions*,
and `cargo xtask lints` now refuses a missing row, a bad disposition, or a
`freeze-by-N` naming a phase that is done or outside phase 21's prerequisites.
CF-39 is frozen. The other thirteen freezes the survey proposed were refuted
by adversarial verification and given later owners. Phase 17's work list is
the breaking half of the open questions, plus ADR-0022 §9's reproduction and
the guard-plan assertion (ADR-0068) and `QueryItem`'s total constructor
(ADR-0069). Phase 18 now runs before phase 13: SY-20's rule at 13 consumes the
convergence declaration 18 builds, and the two had no order between them.

**Verified.** See the phase 16 session log for the gate slices that ran.

---

## 2026-09-29 — phase 15 is done

*Merged as PR #23, squash `3dcba41`.*
Phase 15.

The owner decided `wi-6c9f77`: `CLAUDE.md`'s binding constraint 5 no longer
describes the registry as it stood before `0.2.0`. It states the registry as
read on 2026-09-29, and the MSRV rule it carries is unchanged. That was the last
open exit criterion, so phase 15 is `done`. Its decision atom joins the other
six Weigh-In atoms in `.kb/decisions/`.

**Verified.** See the phase 15 session log.

---

## 2026-09-28 — phase 15 at its exit, with one criterion waiting on the owner

*Merged as PR #22, squash `4c538e7`.*
Phase 15.

The last of the unattended session's work. The adapter pages stop hedging on a
release the registry records. Phase 15's exit criteria are ticked where true:
five of six. The third — no top-level document contradicting the registry in
the present tense — waits on `wi-6c9f77`, `CLAUDE.md`'s binding constraint 5,
which is the owner's to edit. Phase 15 stays `in progress` until it lands.

Merged this session: #18 (`0d59926`), #19 (`13e4dd8`), #20 (`6d35bc6`) and #21
(`5e60b3d`). The Weigh-In defaults it took are listed in phase 15's session log
and in the ledger, for `/weigh:in digest`.

**Verified.** The gate, in the slices named in the phase 15 session log.

---

## 2026-09-28 — every overdue open question has an owner

*Merged as PR #21, squash `5e60b3d`.* Phase 15.

Twenty-eight open questions had passed a deadline of their own — `0.2.0`, phase
12, the `ProjectionStore` freeze or an earlier phase. Each now has an owner in
phase 16, as a decision or as a clause disposition, and eight join the ledgers'
*Open decisions* table. The rule is `wi-0ed2c1`: phase 17 only when answering
breaks a published crate. None did once checked, because the runner is still
behind `happenstance`'s `unstable-projection`, and phase 16 re-reads every
assignment in its own classification item.

**Verified.** See the phase 15 session log.

---

## 2026-09-28 — the KB intake wave, by hand

*Merged as PR #20, squash `6d35bc6`.* Phase 15.

The first intake wave since redkiln retired, written by hand. The six Weigh-In
decision atoms move into `.kb/decisions/` in the neighbouring non-ADR shape,
bodies verbatim. Four open questions close as superseded — the query-union
rule, the testkit's exemption scope, the `0.0.0` reservations and the
pre-commit-only immutability check — and `es-38-and-gap-read-rules-are-unowned`
loses its answered half. `global-versus-per-boundary-visibility-invariant` was
verified and stays open, with phase 16. The orphan `cf-17-cf-14` question is
indexed, and the stale intake README is gone.

**Verified.** See the phase 15 session log.

---

## 2026-09-28 — an accepted decision's body cannot change

*Merged as PR #19, squash `13e4dd8`.* Phase 15.

The owner's answer to `wi-38373d`, built. `cargo xtask lint-kb` fails the gate
when an atom under `.kb/decisions/` that was accepted at the merge base has a
changed body or has gone. Its frontmatter may change only in the supersession
keys and two pointer keys, and `accepted` may only become `superseded` with a
successor named — so a supersession passes, and so does a repointed citation — the one repair the governance atom
allows that a diff can see. It runs in `cargo xtask ci` and in `affected`, not
in `lints`, because it starts `git`. CI's `gate` job now checks out at
`fetch-depth: 0` and names the base in `HS_KB_BASE`; a shallow clone with no
base is an error, never a skip.

**Verified.** See the phase 15 session log.

---

## 2026-09-28 — four small corrections, and the record catches up with PR #17

*Merged as PR #18, squash `0d59926`.* Phase 15.

The handover said PR #17 was still open; `git log` shows it merged as `ae501c5`,
and the entry below now says so. Four of phase 15's items, on one branch because
their work files are disjoint (`wi-faa4be`):
- `happenstance-sqlite`'s crate root and README say *host only*: it does not build
  for `wasm32-unknown-unknown`, and no gate step checks that target.
- `REMEDIATION-HANDOVER.md` and `SESSION-DECISIONS-0.2.0.md` say in their titles
  that they are records, as `HANDOVER.md` already did. Bodies verbatim.
- `[Unreleased]` rides `0.4.0` (`wi-052920`), and phase 17 says so.
- Found in passing: a stale `if: false` in a lint's doc comment, corrected; and a
  phase 13 work item to delete `happenstance-sync`'s placeholder identity types.

Every edited file that is cited by line kept its line count.

**Verified.** See the phase 15 session log.

---

## 2026-09-28 — ingest re-checking is settled, and the documents say so

*Merged as PR #17, squash `ae501c5`.* Phase 15.

`CLAUDE.md` and `happenstance-sync`'s crate root called "does ingest re-check
append conditions" the central open question, and `peer.rs`'s `EventGroup` doc
said the same. The specification settled it in SY-1 – SY-7: six clauses frozen,
and SY-7, compensation authorship, provisional. All three now say so, and so do
two sentences of prose under SY-1 and SY-6 that had quoted the crate's claim. The
crate root's ledger bullets on identity (VT-5) and ordering (SY-19) were as stale
and are corrected with it. What `CLAUDE.md` now names as open is what the
specification defers: SY-14, SY-18, SY-27 and SY-32.

Every edit to a file cited by line — `SPECIFICATION.md`, and the crate's `lib.rs`
and `peer.rs` — kept its line count, so no citation moved. The frozen clauses'
MUSTs, markers and rules are unchanged; only non-normative prose under them was.

**Verified.** `cargo xtask spec-trace`, `cargo run -p xtask -- lints`,
`cargo xtask lint-constitution` and `cargo xtask affected --base main`, all green.
`cargo doc -p happenstance-sync` built with `-D warnings`, which covers the edited
intra-doc links.

---

## 2026-09-28 — the record current, and the registry is not empty

*Merged as PR #16, squash `c0df525`.* Phase 15.

The handover and this log brought current as of `5afcca1`: PR #15's entry names its
rebased commits. Then the top-level documents that still described the registry as
empty — `README.md`'s status legend and its postgres paragraph, `CONTRIBUTING.md`'s
provisional-ADR paragraph and its semver section, and both semver comment blocks in
`ci.yml` — say what is true: seven crates at `0.3.2` on crates.io, and the registry
baseline running since `86a410c`. The rev baseline now watches all seven crates;
`happenstance-postgres` and `happenstance-neon` were left out only because they had
no published predecessor, and the comment that excluded them said they rejoined at
`0.2.0`.

**Verified.** `max_stable_version` is `0.3.2` for all seven crates, measured against
the crates.io API before the README was edited. The gate checks are listed in the
phase 15 session log.

---

## 2026-09-28 — citations moved off a squashed commit

*Merged as PR #15 by **rebase**, not squash: `db99a72` and `5afcca1` on `main`.
The PR-branch commits `6d49501` and `029dfba` are not on `main`.* Phase 15.

PR #14 merged as a squash (`65253fc`), leaving `3916f29` off `main`. Eleven
citations named it; ten now name `f89e184`, where `RUNBOOK.md` and `HANDOVER.md`
are byte-identical to it, and the handover is rewritten. The squash was checked
byte-identical to the PR head `b38d966` before local `main` was moved to it.

**Verified.** `cargo run -p xtask -- lints` green; `RUNBOOK.md` line count
unchanged at 5,704.

---

## 2026-09-28 — the runbook becomes a directory

*Merged as PR #14, squash `65253fc`.* Phase 15.

**Taken stock.** Four read-only audits across the runbook, the backlog, the crates
and specification, and the knowledge base. The findings are the work list in
[phase 15](phases/15-reconcile.md) and the ordering argument in
[`roadmap.md`](roadmap.md). In one line each: every plan-of-record document had
stopped between 2026-09-07 and 09-11; none of the backlog's 190 stories was at
done; nothing defined 1.0; and `happenstance-sqlite` does not build for `wasm32`.

**Changed.** The runbook split into `runbook/`, with `RUNBOOK.md` frozen in place;
the status lint repaired on two defects that let the table drift; phases 15–21
written; the roadmap written; a seed for SQLite on `wasm32`.

**Verified.**
- The xtask unit tests for the changed lints, including three new ones that fail
  on the table as `f89e184` left it.
- `cargo run -p xtask -- lints` green on the new files: 29 status rows against 5
  released versions, both clause ledgers matching §7.2, and V-6's 180 citations
  still resolving.
- The status check watched failing on the real table: phase 12 set back to
  `not started` and the `0.3.2` row removed gave four disagreements. The file
  was restored byte-identical.
- `RUNBOOK.md` and `HANDOVER.md` line counts unchanged: 5,704 and 420.
- `cargo xtask affected --base main` passed: the document checks, fmt, clippy and
  tests for the affected packages.

**Decided, later the same session.** D-1: sync is inside 1.0, overriding the
recommendation. D-2: `.bklg/` is frozen and this runbook tracks the rest. D-3:
delete the merged branches, waiting on a go. The owner then retired redkiln until
`redkiln-rs`, after 1.0, and `CLAUDE.md`, the roadmap, phases 15, 16, 19, 20 and
21, and the status table's phase 21 row were brought into line.

**Executed.** D-3: six squash-merged `lane/*` branches deleted locally and on
origin, and `wip/hs-p0012-benchmark-harness` locally; the tips are in phase 15.
The redkiln plugin disabled for this repository only, and its allowlist entries
removed, in the gitignored `.claude/settings.local.json`.

**Gate.** `cargo xtask ci` green on `lane/runbook-split` ("all checks passed",
exit 0). One step skipped, as its probe reports: LadybugDB projection conformance,
because `ladybug-configured` did not succeed on this machine.

**Not verified.** Nothing further on this change.
