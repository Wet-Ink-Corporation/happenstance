---
id: kb-decision-0121
title: Postgres and Neon append in one server call: a second transaction id orders positions, and keyed advisory locks hold the condition
kind: decision
status: accepted
authority_tier: decision
adr_id: ADR-0121
reversibility: medium
phase: 21
supersedes: kb-decision-0024
superseded_by: null
summary: >-
  Accepted by the owner on 2026-12-31, from the 2026-12-20 baseline audit. Two defects in the Postgres
  and Neon adapters were reproduced against a live PostgreSQL 17 with the shipped migrations.
  (1) The xid8 frontier of ADR-0024 does not hold ES-10: a writer that has drawn its positions
  usually holds no xid yet, so it holds the frontier back for nobody. The shipped probe passes only
  because a fresh sequence's first nextval assigns an xid. (2) A SERIALIZABLE conditional append
  does not see a concurrent READ COMMITTED unconditional append or ingest: two SeatTaken events
  committed under a guard that forbade the second.
  Recommended, and measured: one server function does the whole append. It takes a transaction id,
  draws the positions, then inserts in a subtransaction whose newer id lands on the row as xmin,
  so a reader can tell when everything below a row is final. No allocation lock. Every writer takes
  one shared advisory lock per type and tag; a guard takes the matching exclusive locks and runs at
  READ COMMITTED. It keeps 1.30 of the shipped plain-append rate at 64 writers, where 0.8 was the
  bar; the ordered allocation lock this record first proposed kept 0.37. Many writers guarding one
  tag at once get slower. Supersedes ADR-0024.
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
  - crates/happenstance-postgres/src/event_store/write_group.rs
  - experiments/ordered-allocation/README.md
last_reviewed: 2026-12-31
---

# Postgres and Neon append in one server call: a second transaction id orders positions, and keyed advisory locks hold the condition

**Accepted by the owner on 2026-12-31 (#585).** Proposed 2026-12-22, and revised 2026-12-30 on the
measurement it asked for (#584). It supersedes ADR-0024, and the remedy adds a migration to two
published adapters. Nothing in it was built when it was accepted: Postgres is #586 and Neon is #587.

The revision replaces the mechanism for ES-10. The first draft drew positions under a store-wide
lock, which was correct and missed its own throughput bar. The evidence, the keyed locks and the
fallback are as first proposed.

## Context

ADR-0024 chose `xid8` + `pg_snapshot_xmin` so that `happenstance-postgres` would hold ES-10
without serialising its writers. Every row stamps `pg_current_xact_id()`. Every `read` and `head`
admits only rows where `xact_id < pg_snapshot_xmin(pg_current_snapshot())`
(`crates/happenstance-postgres/src/event_store.rs:246-274`). Neon uses the same predicate.

That argument is sound only if **xid order equals position order**, and nothing in either adapter
makes it so:

- Postgres assigns an xid lazily, at a transaction's first write.
- `nextval` assigns one only on the calls where it WAL-logs the sequence: the first call, then
  every 32nd (`SEQ_LOG_VALS`).
- Postgres draws positions in a statement of its own, before the `INSERT`
  (`event_store.rs:1154-1166`).
- Neon draws them in a subquery before the first row is inserted
  (`crates/happenstance-neon/src/event_store.rs:680-682`).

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

**The shipped probe tests a fresh sequence.** `crates/happenstance-postgres/tests/naive_arm_probe.rs:96-103`
draws the slow writer's position as the first `nextval` on a fresh sequence. That is the only
draw in 32 that assigns an xid, so the probe passes for a reason unrelated to the mechanism.

**What follows:**
- A projection checkpoint can step past an event that lands later, and loses it silently.
- A conditional command can succeed against an event committed before it.
- Every replicated event arrives through ingest, so a sync hub that also takes conditional
  commands is exposed to the second defect.

## Options

**For ES-10:**

- **A. Draw the transaction id and the positions together, under one lock.** This was the first
  proposal. It is correct, and the lock is its whole cost: with the keyed locks it kept 0.37 of the
  shipped plain-append rate at 64 writers. It also allows one allocation per transaction, which
  ingest would have to be rebuilt around, and it holds a session-level lock. **Rejected on the
  measurement.**
- B. Serialise every writer from allocation to commit. Correct, but ADR-0024 measured it at 0.033
  of baseline at 64 writers. It is the SQLite model, and this crate exists not to use it.
- C. Order reads by `(xact_id, position)`. ES-10 as written fails, so it amends a `[FROZEN]` clause
  and every consumer's notion of order. Rejected.
- **G. Order by a second, later transaction id (recommended).** A writer:
  1. takes its transaction id;
  2. draws its positions;
  3. inserts inside a subtransaction. Its id is newer than the draw, and Postgres stores it on the
     row as `xmin`.

  Take a visible row at position `p` whose `xmin` is older than every running transaction. A writer
  that drew below `p` took its first id before its own draw, which came before `p`'s draw, which
  came before that `xmin`. So that writer has finished too, and nothing can appear below `p`.
  The frontier is the highest such row, and a read admits every row up to it.

  Nobody waits. An abandoned draw is a gap (ES-9). A transaction may draw as often as it needs, so
  ingest keeps its shape.

**For the append condition:**

- **D. Keyed transaction advisory locks (recommended).**
  - **Writers.** Every writer takes `pg_advisory_xact_lock_shared` on a key for each event type and
    each tag it writes, before drawing. This covers appends, conditional or not, ingest and write
    groups.
  - **Guards.** A conditional append takes `pg_advisory_xact_lock` (exclusive) on one key per
    query item: one of the item's tags if it has any, otherwise every type it names. It takes the
    union of its keys in key order, then evaluates its guards at `READ COMMITTED`, whose
    statement snapshot comes after the locks are held. Only then does it draw.
  - **Why this is exact.** An event matching an item carries that tag or that type, so its writer
    holds a key the guard needs. A matching writer is therefore either committed and visible to
    the guard, or blocked until the guard commits, and then it draws a higher position.
  - **What it keeps.** Disjoint writers never touch a common key, and shared locks do not conflict
    with each other.
  - **What it removes.** It also closes the asymmetric case, where two conditional appends'
    boundaries overlap in one direction only. And it retires `SERIALIZABLE`, the `40001` retry
    loop and Neon's isolation knob (audit §4.2).

  ADR-0024 rejected tag-keyed locks because they buy only a per-boundary property. Paired with G,
  which carries ES-10 globally, that objection no longer applies.
- E. Run every writer `SERIALIZABLE`. **Insufficient, by reasoning.** U reads nothing C writes, so
  there is no cycle. SSI then orders C before U while U holds the lower position, so the log
  still reads as a violation.
- F. Do not fix it, and document that Postgres and Neon must not mix conditional writers with
  unconditional appends or ingest. Honest, but disqualifying for a sync hub.

**How it is sent.** G and D as separate statements need seven round trips and kept only 0.64. As
**one server function** they need one, where the shipped append needs four. The locks are then held
for the server's work and the commit, never for the network, and a refused guard returns having
drawn no position. One call also fits Neon, which has no interactive transaction to spread it over.

## Measurement

[`experiments/ordered-allocation`](../../experiments/ordered-allocation/README.md): PostgreSQL 16,
4 CPUs, a unix socket. Ratios are to shipped runs either side, median of three rounds.

| Workload | Arm | 1 writer | 8 | 32 | 64 |
|---|---|---:|---:|---:|---:|
| Plain appends | first proposal | 0.75 | 0.61 | 0.45 | **0.37** |
| | recommended | 1.61 | 0.92 | 1.34 | **1.30** |
| Guards on different tags | first proposal | 0.79 | 4.5 | 31 | 31 |
| | recommended | 0.96 | 4.3 | 50 | 50 |
| Guards all on one tag | first proposal | 0.73 | 0.17 | 0.12 | 0.09 |
| | recommended | 0.86 | 0.16 | 0.11 | 0.09 |

| Eight seconds on one tag | Events lost to a reader | Guards bypassed |
| --- | ---: | ---: |
| shipped, 8 writers | 1,229 of 35,750 | 9,539 |
| shipped, 64 writers | 2,363 of 18,403 | 740 |
| recommended, 8, 32 and 64 writers | 0 | 0 |

- **Plain appends clear the 0.8 bar.** The mechanism itself costs about a quarter: the shipped
  append folded the same way, and still unsafe, reaches 1.79. The single call pays for it.
- **Guards on different tags get much faster**, because the shipped arm spends its time on
  `SERIALIZABLE` conflicts between writers that share nothing.
- **Many guards on one tag get slower**, and this is the real cost. They queue on one lock, and
  each finds its decision stale when its turn comes. The shipped rate it is compared with includes
  appends that broke their guard, so it is not a rate anyone can have. A variant that lets stale
  waiters leave early did not help.

## Decision

Adopt G and D, in one server function per write path, in `happenstance-postgres` and
`happenstance-neon`. Neon is measured with its own change (#587) against the same bar before it
ships.

### What acceptance changes

**Schema.**
- A migration adds the functions and changes no table.
- The same release adds the stored `schema_version` of #579. Old binaries bypass the locks, so a
  rolling deploy would mix safe and unsafe writers: an older binary must refuse a newer schema, and
  the upgrade is stop-the-writers, as the re-mint procedure already is.

**Adapters.**
- Every write path takes its keys before drawing, in key order, and inserts in a subtransaction.
- **Every later `UPDATE` of a row in the transaction that wrote it also runs in a subtransaction.**
  A bare one puts the first id back on the row and loses events. `write_group::stamp` is such an
  `UPDATE` today, and the experiment reproduces the loss.
- `read`, `head` and the group reads use the new frontier. It is one subquery inside the same
  statement as the read, so both see one snapshot. `xact_id` is still written, and nothing reads it.
- The conditional path runs at `READ COMMITTED`, and the function refuses anything higher.
- `lock_timeout` expiry maps to `Busy`.

**Lock-table bound.**
- A batch can name more distinct keys than `max_locks_per_transaction` admits.
- The plan to verify:
  - Every writer takes one store-wide key shared.
  - A writer over a key cap takes it exclusive instead.
  - Every guard takes it shared, or exclusive when one of its items is unconstrained.
- Escalation then serialises only the rare oversized writer.
- Hash collisions cost false contention, never a missed conflict.

**Probe and suite.**
- `naive_arm_probe` warms the sequence and asserts that the slow writer holds no id after drawing.
  It must fail on today's arm and pass on the new one.
- A live test runs a multi-group ingest with compensation beside a concurrent writer, and checks
  that no position appears beneath an observed one. It must fail if the stamp is a bare `UPDATE`.
- Add testkit rules (#588), each with an in-testkit mutant that evaluates its guard on a snapshot
  taken before a concurrent writer committed:
  - a guard against a concurrent unconditional append;
  - a guard against concurrent ingest;
  - two guards whose boundaries overlap in one direction only.
- Then answer `kb-open-question-off-poll-visibility-defect-001` with a fixture hook that holds a
  writer between allocation and commit (#589).

**Records.**
- ADR-0024's status is now `superseded`, naming this record.
- ADR-0071 is untouched: ES-10 stays global.
- No `[FROZEN]` clause changes: ES-10 and the append condition were always required, and this
  makes them true.
- A refused conditional append now burns no position, because it refuses before it draws.

**Versioning.**
- No public type changes, so this is not a semver break.
- It ships with a migration, so it is at least a minor.

### Costs

- The one-tag case above.
- Two transaction ids per append, so a busy store reaches its anti-wraparound vacuum in half the
  appends.
- `xmin` is a system column. Postgres documents it, and restoring a dump gives every row a new
  one, which is safe: the rows are simply all committed.
- As today, any long transaction on the server that holds an id holds every reader back
  (ADR-0071). The frontier query then also walks back over the rows that are waiting.

### Flip

These would change the answer:
- The implementation in the adapter missing 0.8 at 64 disjoint writers.
- `lock_timeout` behaviour that turns ordinary same-tag contention into a `Busy` storm.
- A deployment whose main load is many writers guarding one tag.
- A Neon endpoint on which one call is not faster than the shipped request.

### Not decided here

- The key encoding and namespace: two-integer advisory keys with a happenstance class id are the
  prototype's choice.
- The key cap.
- Whether `happenstance-postgres`'s `LivePostgresProjectionStore` needs anything; it does not
  write events.
