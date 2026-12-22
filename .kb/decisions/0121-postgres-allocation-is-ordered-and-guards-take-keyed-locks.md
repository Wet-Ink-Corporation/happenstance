---
id: kb-decision-0121
title: Postgres and Neon allocate positions in xid order, and an append condition is held by keyed advisory locks
kind: decision
status: proposed
authority_tier: decision
adr_id: ADR-0121
reversibility: medium
phase: 21
supersedes: null
superseded_by: null
summary: >-
  Proposed 2026-12-22 for the owner, from the 2026-12-20 baseline audit. Two defects in the Postgres
  and Neon adapters were reproduced against a live PostgreSQL 17 with the shipped migrations.
  (1) The xid8 frontier of ADR-0024 does not hold ES-10: a writer that has drawn its positions
  usually holds no xid yet, so it holds the frontier back for nobody. The shipped probe passes only
  because a fresh sequence's first nextval assigns an xid. (2) A SERIALIZABLE conditional append
  does not see a concurrent READ COMMITTED unconditional append or ingest: two SeatTaken events
  committed under a guard that forbade the second.
  Recommended, prototyped against the same server: allocate through one server-side function whose
  critical section assigns the xid and draws the positions, which makes xid order position order;
  and replace SERIALIZABLE with keyed transaction advisory locks. Every writer takes one shared lock
  per event type and tag it writes; a guard takes the matching exclusive locks, then evaluates at
  READ COMMITTED. Disjoint writers still never wait on each other. Acceptance is conditional on a
  throughput measurement, and on acceptance this supersedes ADR-0024.
depends_on:
  - kb-decision-0024
  - kb-decision-0071
related:
  - kb-decision-0013
  - kb-decision-0118
  - kb-open-question-off-poll-visibility-defect-001
  - kb-open-question-global-vs-boundary-visibility-001
  - kb-reference-position-visibility-adapter-remeasurement-001
source_paths:
  - references/evaluation/review-baseline-audit-2026-12-20.md
  - crates/happenstance-postgres/src/event_store.rs
  - crates/happenstance-postgres/src/event_store/ingest.rs
  - crates/happenstance-postgres/tests/naive_arm_probe.rs
  - crates/happenstance-neon/src/event_store.rs
  - crates/happenstance-postgres/migrations/0001_event_log.sql
last_reviewed: 2026-12-22
---

# Postgres and Neon allocate positions in xid order, and an append condition is held by keyed advisory locks

**Proposed 2026-12-22.** This needs the owner. It reopens an accepted decision, ADR-0024, and
the remedy adds a migration to two published adapters. Nothing in it is applied yet.

It is numbered after ADR-0116 to ADR-0120, which are open in #550 and not yet on `main`, and
its `related` pointer to ADR-0118 resolves once #550 lands. Nothing here depends on ADR-0118's
content.

## Context

ADR-0024 chose `xid8` + `pg_snapshot_xmin` so that `happenstance-postgres` would hold ES-10
without serialising its writers. Every row stamps `pg_current_xact_id()`. Every `read` and `head`
admits only rows where `xact_id < pg_snapshot_xmin(pg_current_snapshot())`
(`crates/happenstance-postgres/src/event_store.rs:234-246`). Neon uses the same predicate.

That argument is sound only if **xid order equals position order**, and nothing in either adapter
makes it so:

- Postgres assigns an xid lazily, at a transaction's first write.
- `nextval` assigns one only on the calls where it WAL-logs the sequence: the first call, then
  every 32nd (`SEQ_LOG_VALS`).
- Postgres draws positions in a statement of its own, before the `INSERT`
  (`event_store.rs:1154-1166`).
- Neon draws them in a subquery before the first row is inserted
  (`crates/happenstance-neon/src/event_store.rs:635`).

So in the common case a writer holds positions and no xid, and the frontier waits for nobody.

The append condition has a separate hole:

- A conditional append runs `SERIALIZABLE` (`event_store.rs:976`).
- An unconditional append runs at the pool's `READ COMMITTED`. Its stated premise is that it
  "cannot conflict with anything" (`event_store.rs:793-797`).
- Ingest also runs at `READ COMMITTED` (`event_store/ingest.rs:416`).
- Neon makes the same split (`event_store.rs:850-856`).

PostgreSQL's SSI tracks read/write dependencies only between `SERIALIZABLE` transactions. A
`READ COMMITTED` insert into a serializable reader's predicate is therefore invisible to the
conflict check.

The conformance suite catches neither defect:
- ES-10's rule passes a naive arm (`kb-open-question-off-poll-visibility-defect-001`).
- No rule mixes conditional writers with unconditional ones or with ingest
  (`crates/happenstance-testkit/src/concurrency.rs`).

## Evidence

The evidence comes from PostgreSQL 17 in a disposable container, with the four shipped migrations
applied and the shipped predicate used verbatim. Two `psql` sessions were interleaved through
FIFOs. The full transcripts are in
`references/evaluation/review-baseline-audit-2026-12-20.md` §3.

| Case | Interleaving | Result |
| --- | --- | --- |
| ES-10, sequence warmed by 40 calls | A draws 41 (`pg_current_xact_id_if_assigned()` is `NULL`); B draws 42, inserts, commits | reader sees `[42]`, then `[41,42]`: **41 appears beneath an observed 42** |
| ES-10, fresh sequence (the shipped probe's case) | same | `[]`, then `[1,2]`: A's first-ever `nextval` assigned it an xid |
| Append condition | C `SERIALIZABLE` finds no `SeatTaken`; U, at `READ COMMITTED`, inserts `SeatTaken` at 1 and commits; C inserts at 2 and commits | **both commit**; C's guard ("no `SeatTaken` after `None`") was violated |

**The shipped probe tests a fresh sequence.** `crates/happenstance-postgres/tests/naive_arm_probe.rs:73-101`
draws the slow writer's position as the first `nextval` on a fresh sequence. That is the only
draw in 32 that assigns an xid, so the probe passes for a reason unrelated to the mechanism.

**What follows:**
- A projection checkpoint can step past an event that lands later, and loses it silently.
- A conditional command can succeed against an event committed before it.
- Every replicated event arrives through ingest, so a sync hub that also takes conditional
  commands is exposed to the second defect.

## Options

**For ES-10:**

- **A. An ordered allocation critical section (recommended).** One server-side function,
  `happenstance_allocate(n)`, does the following:
  1. Refuses if the transaction already holds an xid.
  2. Takes a session advisory lock on a fixed key.
  3. Calls `pg_current_xact_id()` and draws `n` values.
  4. Releases the lock, including on its exception path.

  Writers serialise only for the microseconds of one function call, with no client round trip
  inside it, so whole transactions do not serialise. Position order then equals xid order among
  happenstance's writers, and the frontier argument holds.

  The refusal in step 1 matters. A writer that took its xid earlier could otherwise draw a later
  position with an older xid.

  **So a transaction allocates exactly once, and re-entry cannot be allowed instead.** Suppose
  writer A, holding xid x1, draws again after writer B, holding a newer xid x2, has drawn. A's
  second position is above B's, but its xid is older. When A commits while B is in flight, B's
  row can later appear beneath A's observed position.

  Today's ingest allocates once per group (`crates/happenstance-postgres/src/event_store/ingest.rs:521`)
  and again for compensation (`:559`), all in one transaction. Under A it must instead draw
  every position the call can need in one `happenstance_allocate(n)` up front. It may over-draw,
  for example to cover compensation that turns out not to be needed, because gaps are permitted
  (ES-9).

- B. Serialise every writer from allocation to commit, with a transaction-level advisory lock.
  This is correct, but it is the constant-lock arm ADR-0024 measured at 0.033 of baseline at 64
  writers. It is the SQLite model, and this crate exists not to use it.
- C. Order reads by `(xact_id, position)` instead of `position`. The visible prefix then only grows
  at its end, but ES-10 as written fails. That means amending a `[FROZEN]` clause and every
  consumer's notion of order. Rejected.

**For the append condition:**

- **D. Keyed transaction advisory locks (recommended).**
  - **Writers.** Every writer takes `pg_advisory_xact_lock_shared` on a key for each event type and
    each tag it writes, before allocating. This covers appends, conditional or not, ingest and
    write groups.
  - **Guards.** A conditional append takes `pg_advisory_xact_lock` (exclusive) on one key per
    query item: one of the item's tags if it has any, otherwise every type it names. It takes the
    union of its keys in key order, then evaluates its guards at `READ COMMITTED`, whose
    statement snapshot comes after the locks are held. Only then does it allocate.
  - **Why this is exact.** An event matching an item carries that tag or that type, so its writer
    holds a key the guard needs. A matching writer is therefore either committed and visible to
    the guard, or blocked until the guard commits, and then it allocates a higher position.
  - **What it keeps.** Disjoint writers never touch a common key, and shared locks do not conflict
    with each other.
  - **What it removes.** It also closes the asymmetric case, where two conditional appends'
    boundaries overlap in one direction only. And it retires `SERIALIZABLE`, the `40001` retry
    loop and Neon's isolation knob (audit §4.2).

  This is ADR-0024's tag-keyed lock arm, which measured 0.935 of baseline. ADR-0024 rejected it
  because it buys only a per-boundary property. Paired with A, which carries ES-10 globally, that
  objection no longer applies.
- E. Run every writer `SERIALIZABLE`. **Insufficient, by reasoning.** U reads nothing C writes, so
  there is no cycle. SSI then orders C before U while U holds the lower position, so the log
  still reads as a violation.
- F. Do not fix it, and document that Postgres and Neon must not mix conditional writers with
  unconditional appends or ingest. That is honest but disqualifying for a sync hub. It is the
  fallback only if D fails its measurement.

## Prototype

Both A and D were run against the same server.

- **A.** The warm ES-10 interleaving, with `happenstance_allocate(1)` in place of `nextval`,
  reads `[]` while 41 is in flight, then `[41,42]`. Nothing appears beneath an observed position.
- **D.** One key on `type:SeatTaken`, both orders:
  - **Guard first:** the unconditional writer blocks on its shared lock until the guarded append
    commits, then lands at 2.
  - **Writer first:** the guard blocks until the in-flight writer commits, then sees position 1 and
    refuses.

The prototype is not the implementation. It used one key, one event per writer, one allocation
per transaction and no timeouts. It did not exercise a multi-group ingest or compensation.

## Decision (proposed)

Adopt A and D in `happenstance-postgres` and `happenstance-neon` before `1.0.0-rc.1`, **subject to
a measurement**. Rerun `experiments/position-visibility` with these arms:
- shipped;
- A alone;
- A + D;

each at 1/8/32/64 writers, with both disjoint and same-tag contention. A + D must keep
disjoint-writer throughput at or above **0.8** of the shipped arm at 64 writers. The owner may
set another threshold. If it fails, F is the fallback, written into each adapter's crate root and
README.

### What acceptance changes

**Schema.**
- Migration `0005` adds `happenstance_allocate`.
- The same release adds the stored `schema_version` the audit's §4.7 asks for. Old binaries
  bypass the locks, so a rolling deploy would mix safe and unsafe writers: an older binary must
  refuse a newer schema, and the upgrade is stop-the-writers, as the re-mint procedure already is.

**Adapters.**
- Every write path takes its keys before allocating, in key order.
- Every write transaction allocates exactly once. Ingest draws the whole call's positions,
  compensation included, in one call, over-drawing where it must. Neon's multi-group single
  round trip is checked against the same constraint.
- Allocation goes through the function.
- The conditional path runs `READ COMMITTED` behind its exclusive keys.
- `lock_timeout` expiry maps to `Busy`.
- Neon folds the locks and the function into its one round trip.

**Lock-table bound.**
- A batch can name more distinct keys than `max_locks_per_transaction` admits.
- The plan to verify:
  - Every writer takes a global key `G` shared.
  - A writer over a key cap takes `G` exclusive instead.
  - Every guard takes `G` shared, or exclusive when one of its items is unconstrained.
- Escalation then serialises only the rare oversized writer.
- Hash collisions cost false contention, never a missed conflict.

**Probe and suite.**
- A live test runs a multi-group ingest with compensation under A, alongside a concurrent
  writer. It checks that the ingest succeeds and that no position appears beneath an observed
  one.
- `naive_arm_probe` warms the sequence and asserts that the slow writer holds no xid after
  drawing. It must fail on today's arm and pass on A.
- Add testkit rules, each with an in-testkit mutant that evaluates its guard on a snapshot taken
  before a concurrent writer committed:
  - a guard against a concurrent unconditional append;
  - a guard against concurrent ingest;
  - two guards whose boundaries overlap in one direction only.
- Then answer `kb-open-question-off-poll-visibility-defect-001` with a fixture hook that holds a
  writer between allocation and commit.

**Records.**
- ADR-0024's status becomes `superseded`, naming this record.
- ADR-0071 is untouched: ES-10 stays global.
- No `[FROZEN]` clause changes: ES-10 and the append condition were always required, and this
  makes them true.
- ADR-0118 (in #550) is unaffected, except that a refused conditional append now burns nothing, because it
  refuses before it allocates.

**Versioning.**
- No public type changes, so this is not a semver break.
- It ships with a migration, so it is at least a minor.

### Flip

These would change the answer:
- A + D below the threshold.
- `lock_timeout` behaviour that turns ordinary same-tag contention into a `Busy` storm.
- A Neon endpoint that cannot hold a session advisory lock across one function call.

### Not decided here

- The key encoding and namespace: two-integer advisory keys with a happenstance class id are the
  prototype's choice.
- The key cap.
- Whether `happenstance-postgres`'s `LivePostgresProjectionStore` needs anything; it does not
  write events.
