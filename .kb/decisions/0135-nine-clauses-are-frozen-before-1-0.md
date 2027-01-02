---
id: kb-decision-0135
title: The last nine clauses 1.0.0 was waiting on are frozen, and CF-34 binds the adapter suite only
kind: decision
status: accepted
authority_tier: decision
adr_id: ADR-0135
reversibility: low
phase: 21
supersedes: null
superseded_by: null
summary: >-
  Accepted 2027-01-02 by the owner (#628). PS-40, PS-41, PS-42, CF-17, CF-34, CF-46, SY-41 and SY-42 move from
  PROVISIONAL to FROZEN, and CF-14 from DEFERRED to FROZEN. Every rule these clauses name ran green
  on CI run 53189720052, on each store that can run it, and all eight wrong runners PS-41 and PS-42 name were
  built and fail. CF-34 gains two sentences on the owner's answer: it binds what an adapter has to
  pass, and does not govern this project's own tests. Each old falsifier stays as what reopens its
  clause. Eight clauses stay provisional and one deferred, every one renewed past 1.0, and no
  freeze-by row is left in the ledger.
depends_on:
  - kb-decision-0066
  - kb-decision-0109
  - kb-decision-0123
  - kb-decision-0124
  - kb-decision-0126
  - kb-decision-0131
related:
  - kb-decision-0107
  - kb-decision-0115
  - kb-decision-0133
  - kb-open-question-cf-17-cf-14-markers-001
  - kb-open-question-cf-33-cf-34-scope-001
source_paths:
  - spec/SPECIFICATION.md
  - runbook/ledgers.md
  - harness/workerd/src/restart.rs
  - crates/happenstance/tests/projection_scopes.rs
  - crates/happenstance/tests/fan_out/query_changed.rs
last_reviewed: 2027-01-02
---

# The last nine clauses `1.0.0` was waiting on are frozen, and CF-34 binds the adapter suite only

**Accepted 2027-01-02** by the owner, who chose "Accept and merge" over waiting for the seven-day
run. The owner asked for this pass over PS-40, PS-41, PS-42, CF-46, SY-41 and
SY-42, then added CF-14, CF-17 and CF-34. No long-form record exists; this atom is the record.

## Context

A `[FROZEN]` clause is a semver promise from `1.0.0`. Nine clauses were not frozen and had no reason
left to wait. Six carried `freeze-by-20` in `runbook/ledgers.md`, which has to be empty before `1.0.0`
(#192). CF-14 and CF-17 were renewed past 1.0 until a run observed a real Durable Object eviction,
and the `workerd` job has done that since #262. CF-34 waited for the answer to one question about
its scope.

## Evidence

**The rules.** CI run 53189720052, on `main` at `20b82183`, every job green. "Ran" means it passed
and was not declined. A dash means the rule does not apply there. "Not asked" means the fixture
reads its own writes, so the rule passes without checking anything: only Postgres and Neon exercise
CF-46, and they are the two its ledger row asked for.

| Clause | Rule | Gate (SQLite, in-memory) | Postgres | Neon | `workerd` |
|---|---|---|---|---|---|
| PS-40 | `a_checkpoint_is_not_resumed_against_another_store`, `a_view_refuses_another_sqlite_file` | ran | – | – | – |
| PS-40 | `a_view_refuses_another_postgres_log_and_resumes_its_own` | – | ran | – | – |
| PS-40 | `a_large_position_is_kept_exactly` | ran | ran | ran | ran |
| PS-41 | `several_scopes_are_one_query`, and in a fan-out | ran | – | – | – |
| PS-42 | `a_changed_query_stops_the_run`, and in a fan-out | ran | – | – | – |
| CF-46 | `a_fixture_that_trails_its_own_appends_can_settle` | not asked | ran | ran | not asked |
| SY-41 | `a_pull_never_stalls_behind_an_oversized_group` | ran | ran | ran, byte shape only | ran |
| SY-42 | `a_reused_identity_is_skipped_and_reported` | ran | ran | ran | ran |
| CF-14, CF-17 | `acknowledged_writes_survive_a_reopen` | ran on SQLite, declined in memory | ran | ran | ran |
| CF-17 | `committed_rows_and_checkpoint_survive_a_reopen` | ran on SQLite, declined in memory | ran | ran | ran |

**The wrong runners.** PS-41 named two that nobody had written, and PS-42 four. Each was built in a
throwaway copy on 2027-01-01 and run against `happenstance`'s own tests. None is kept in the tree.

| Wrong runner | A test that fails |
|---|---|
| PS-41 W3, one read per scope, concatenated | `several_scopes_are_one_query` |
| PS-41 W4, an empty set read as everything | `no_scopes_is_refused_before_anything_is_read` |
| PS-42 W1, no record compared | `a_changed_query_stops_the_run` |
| PS-42 W2, a record keyed by the query | `a_changed_query_stops_the_run` |
| PS-42 W3, a built view with no record is refused | `a_view_without_a_record_is_adopted` |
| PS-42 W4, the record written after the first chunk | `a_record_that_cannot_be_written_stops_the_run` |

**A real eviction.** In CI's `workerd` job an object is evicted, or hibernates, between two requests.
Five rules hold across it, and three wrong stores fail only across it
(`harness/workerd/src/restart.rs`, `harness/workerd/test/restart.test.ts`).

## Decision

1. **PS-40, PS-41, PS-42, CF-46, SY-41 and SY-42 are `[FROZEN]`**, with their text unchanged.
2. **CF-14 is `[FROZEN]`.** Its question was whether unlike stores could honour a reopen with one
   shape. They do, and "durable" needs no grading. Its *fault* half was always ES-35's, and ES-35
   stays `[PROVISIONAL]` for it.
3. **CF-17 is `[FROZEN]`.** The eviction is observed from outside the fixture, because a test inside
   the object cannot restart it, and that is why the clause names the weaker operation.
4. **CF-34 is `[FROZEN]` with two sentences added:** "This binds what an adapter has to pass. It does
   not govern this project's own tests." The owner chose this over widening the clause to every test
   in the gate. So `happenstance-sqlite`'s ratio test stays. CF-33's text does not change, and it
   already binds conformance rules only. Whether a timed test of our own is a good one is a question
   for `standards/rust/`.
5. **Each old falsifier is now what reopens its clause.** From `1.0.0`, loosening one of these is a
   major version.

## What this does not show

- **Nobody outside this project is known to run any of it.** "No falsifier shown" is an absence of
  reports, not of problems.
- **PS-42 is hours old as a release.** Its ledger row asked for a green run through a release, and
  the first one to carry it is `1.0.0-rc.1`, published the day before this record was accepted. CF-46, SY-41 and
  SY-42 first shipped in `0.9.0`, and PS-40 and PS-41 in `0.8.0`.
- **CF-17's eviction is a local one.** A deployed object's is recorded and not asserted, and a
  browser reload was tried by hand.
- **The seven-day run (#559) and the outside reader (#166) have not reported.** If either shows one of
  these clauses wrong before `1.0.0`, a superseding record changes it at no cost to users.

## Alternatives that lost

- **Leave the nine past 1.0.** It keeps the option to change them. But people would build on a
  checkpoint or a sync report that the specification calls unsettled, and six of these rows have to
  close before `1.0.0` either way.
- **Wait for the seven-day run.** The run exercises one Durable Object. It could fire CF-14's or
  CF-17's reopening condition, and the door stays open until `1.0.0` for that.
- **Widen CF-34 to every test in the gate.** It would forbid the one test that stops a quadratic
  append from coming back.

## Costs

No code changes. A third-party adapter takes on CF-46's settle and CF-17's stated mechanism as
fixed obligations, and a third-party peer takes on SY-41's and SY-42's.

## Door

Two-way until `1.0.0`, by a superseding record. One-way after it.
