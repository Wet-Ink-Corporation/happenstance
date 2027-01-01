---
id: kb-open-question-cf-17-cf-14-markers-001
title: A declaration MUST landed on CF-17's text; its marker and CF-14's did not move with it
kind: open_question
status: superseded
superseded_by: kb-decision-0135
authority_tier: note
summary: >-
  CF-17 is PROVISIONAL and CF-14 is DEFERRED. A lane closing the audit's L1-2 finding added a
  MUST to CF-17's text — a fixture declaring REOPEN supported MUST discard state over a medium
  outside the process's hold and MUST state the mechanism, or decline the capability with that as
  its stated reason — and landed NoopReopenFixture and a named test,
  reopen_over_claiming_is_undetectable_and_this_is_the_record, as the wrong implementation the
  declaration is written against. CLAUDE.md and CF-17's own bracket are explicit that moving a
  maturity marker is an ADR's act, and adding a MUST to a PROVISIONAL clause's text is not the
  same act as moving it, so neither marker changed. What is open is whether the new declaration
  obligation is itself sufficient grounds to lift CF-17, and whether CF-14's DEFERRED marker
  should be reconsidered now that the rejected shape it names has a documented wrong
  implementation to test against. Both adapters CF-14's deferral names as unanswered — HS-P0013
  and HS-P0014 — still have not answered, and both are the shape where an empty reopen is most
  tempting: a Durable Object's storage surviving an eviction, and a one-shot HTTP client with no
  connection to close at all.
  Resolved 2027-01-01 by kb-decision-0135: both clauses are FROZEN. Every durable adapter expresses a reopen with the one shape, nothing needed grading, and the workerd job observes a real eviction from outside the fixture. CF-14's fault half stays ES-35's.
depends_on: []
related:
  - kb-decision-0135
  - kb-decision-0012
  - kb-open-question-provisional-falsifiers-001
  - kb-open-question-cf-40-ownership-001
  - kb-concept-mutation-kind-tethered-bar-001
  - kb-open-question-dagger-convention-vs-maturity-markers-001
  - kb-open-question-model-only-kind-memberless-001
source_paths:
  - .kb/_intake/remediation-2026-09-04-briefs/stated-only-defects-and-the-reopen-must.md
  - spec/SPECIFICATION.md
last_reviewed: 2027-01-01
---

# A declaration MUST landed on CF-17's text; its marker and CF-14's did not move with it

## What is true today

`spec/SPECIFICATION.md:8977-8998` (CF-17, `[PROVISIONAL]`) now reads: a fixture declaring
`REOPEN` supported **MUST** make `reopen` discard process-level state over a medium that
outlives the process's hold on it, **MUST** state the mechanism, and a fixture over a store with
no such medium **MUST** decline the capability with that as its stated reason. The clause's
`Rejects:` paragraph names `NoopReopenFixture` (`crates/happenstance-testkit/tests/`) as what the
MUST is written against — a fixture that declares `REOPEN` supported and overrides `reopen` with
an empty body over a volatile store, never reaching the trait's panic. It is explicitly **not** a
registered `Kind::Mutant`, because no rule of the event-store family can reject it: arming a
mid-batch fault has a port-observable consequence (the append must answer `Err`, CF-39's
concern), and reopening has none. `reopen_over_claiming_is_undetectable_and_this_is_the_record`
in `tests/mutation_coverage.rs` carries the hazard instead — it drives the fixture through every
rule, asserts it fails none, and asserts it converts three durability rules from reported skips
into passes while an honest twin one line apart reports them as skips.

CF-14 (`spec/SPECIFICATION.md:8861-8893`, `[DEFERRED]`) is unchanged by this work. Its deferral
was already about a different axis — whether a `reopen` capability can be honoured by rusqlite, a
Durable Object and a one-shot HTTP client with one shape, or whether "durable" needs grading —
and one of the three (`happenstance-sqlite`) has already answered with no grading needed, per the
clause's own text. What remains deferred is the two that have not: `happenstance-cloudflare`
(HS-P0013) and `happenstance-neon` (HS-P0014).

## What is not decided

Whether the declaration obligation added to CF-17's text is itself sufficient evidence to lift
the marker from `[PROVISIONAL]` to `[FROZEN]`. The marker's own falsifier — "a legitimate adapter
that is durable and cannot express even a reopen through this contract" — is about the
**capability's shape**, and the new MUST is about **declaring which side of it a fixture is on**;
whether closing the declaration hole moves the needle on the shape question is a judgement the
brief that landed the MUST declined to make, on the ground that CLAUDE.md and the clause's own
bracket reserve marker moves for a decision record.

Separately, whether CF-14's `[DEFERRED]` status should be revisited now that the rejected case
its own clause once said "nothing in the workspace could fail such a store" against — an adapter
acknowledging before durability is guaranteed — sits beside a family (CF-17's `REOPEN` rules)
that has grown a named, driven wrong implementation of the adjacent hazard. Whether that changes
anything about CF-14's own experiment-shaped deferral, which is about grading "durable" across
three unlike adapters rather than about a missing wrong implementation, is unsettled and belongs
to whoever owns both markers.

## What forces it

The two adapters CF-14's deferral names as unanswered reaching a state where their `reopen` (or
their declination of `REOPEN`) can be observed: `happenstance-cloudflare`'s Durable Object
storage surviving an isolate eviction, and `happenstance-neon`'s connectionless HTTP shape, which
has no live handle to invalidate at all and may simply decline the capability. Either answering
is also the event that would let CF-17's falsifier actually discriminate again, since today's only
answer (`happenstance-sqlite`) is the adapter the marker's own text says did not force the split.

## Phase 16 — 2026-09-29

**Clause dispositions: CF-17 `[PROVISIONAL]` and CF-14 `[DEFERRED]` are both `renew-past-1.0`**,
jointly (`runbook/ledgers.md`, *The 1.0 dispositions*; `kb-decision-0066`). The falsifier for both: phase 19a's `REOPEN` verdict for
in-browser storage (memory, IndexedDB, OPFS), or a `workerd`-class run that observes a real Durable
Object eviction. That answers the first question here: **the declaration MUST is not enough to
lift CF-17.** Freezing it on the Neon and Postgres declarations
(`crates/happenstance-neon/tests/support/mod.rs:133`, `crates/happenstance-postgres/tests/support/mod.rs:443`)
was proposed and refuted on 2026-09-29, because Cloudflare's `REOPEN` is expressed over a
`node:sqlite` shim rather than over Durable Object storage outliving its isolate.

The marker text is half stale: it still says HS-P0013 and HS-P0014 *"have not answered"*
(`spec/SPECIFICATION.md:9167-9168`), and Neon has. The renewal edit corrects that. The surface is
additive either way: `Fixture`'s capability consts are defaulted (ADR-0042). **Owner now:
phase 19a, or phase 17's `workerd` sibling job, whichever observes first.**

## Evidence from #262 — 2026-10-13

Recorded as evidence only. **Neither marker moved**, and no decision record was written: the
disposition stays the owner's, as phase 16 left it.

The `workerd` job is now the "`workerd`-class run that observes a real Durable Object eviction"
this atom's phase-16 section names, but it observes it **outside** the one `REOPEN` shape, as
rules phased across two requests:

- `harness/workerd/src/restart.rs` and `test/restart.test.ts`: five rules write, the object is
  evicted from the runner (or hibernates through `workerd`'s 10-second inactivity timer with a
  hibernatable WebSocket held), and the rules assert on the new instance. The adapter passes all
  five; three wrong stores (`instance-log`, `fresh-high-water`, `mints-per-open`) fail exactly
  their registry rows and only when the restart happens. Each instance names itself, so no cell
  passes over a restart that did not happen.
- `harness/workerd/src/idle.rs` and `test/idle.test.ts`: an idle object holding the store, with
  and without a partly read stream, is evicted by that timer at 12 s and not at 8 s, and a control
  with a pending timer is not evicted.

What it does not reach: state in the isolate's globals survives a local eviction (the wasm
instance stands), and the deployed leg records hibernation and idle eviction without asserting
them. Whether a local-`workerd` observation outside `Fixture::REOPEN` fires CF-17's falsifier, or
answers CF-14's question for HS-P0013, is the open part.

## 2027-01-01: resolved by ADR-0135

[`kb-decision-0135`](../decisions/0135-nine-clauses-are-frozen-before-1-0.md) freezes both clauses.

1. **Does the declaration MUST lift CF-17?** Not on its own, as phase 16 said. The `workerd` job's
   observed eviction does, together with browser storage needing nothing more from the contract. The
   clause's text is unchanged.
2. **CF-14's question** is answered: SQLite, the Durable Object, Postgres and Neon honour a reopen with
   one shape, and "durable" needs no grading. A store that loses a write to a real fault is ES-35's, which stays
   `[PROVISIONAL]`.
3. **An eviction observed outside `Fixture::REOPEN` counts.** A test inside the object cannot restart
   it, which is why CF-17 names the weaker operation.
