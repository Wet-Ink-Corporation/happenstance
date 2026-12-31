---
id: kb-decision-0126
title: A fixture that declines read-your-own-writes must settle, or the suite fails
kind: decision
status: proposed
authority_tier: decision
adr_id: ADR-0126
reversibility: low
phase: 21
supersedes: null
superseded_by: null
summary: >-
  Proposed 2026-12-31 for #580; the owner has not ruled on it. A fixture may decline
  READ_YOUR_OWN_WRITES and keep the provided settle_frontier, which answers Settled::Nothing. Every
  rule that reads back its own append then skips, a skip is a pass to libtest, and an adapter is
  green on about a fifth of the suite. Proposed: one more rule,
  a_fixture_that_trails_its_own_appends_can_settle, fails such a fixture, and CF-46 is minted
  PROVISIONAL to state it. CF-42 stays as it is frozen: the read-back rules still skip. What it
  costs is CF-42's named case, a read replica that cannot tell when everything held is visible,
  which would now fail rather than pass on skips. Rejected: turning each skip into a failure, a
  synchronous check emitted by the suite macro, and leaving it to CI.
depends_on:
  - kb-decision-0099
  - kb-decision-0107
related:
  - kb-decision-0066
  - kb-decision-0113
source_paths:
  - crates/happenstance-testkit/src/suite.rs
  - crates/happenstance-testkit/tests/mutation_coverage/unsettled.rs
  - spec/SPECIFICATION.md
last_reviewed: 2026-12-31
---

# A fixture that declines read-your-own-writes must settle, or the suite fails

**Proposed on 2026-12-31. The owner has not accepted it.** The change that implements it is in the
same pull request, which stays open until the owner has decided.

## Context

CF-42 lets a fixture whose reads trail its appends say so, and gives it `settle_frontier` to wait
in. A fixture that declines the capability and does not override the method answers
`Settled::Nothing`, and each rule that reads back its own append reports a skip. libtest counts a
skip as a pass.

The two live jobs in this repository fail on such a skip, by a `grep` over the run
(`.github/workflows/ci.yml`). An adapter outside it has no such step, and its author is the person
most likely to have declined the capability to clear a red rule.

## Decision

1. **One more rule in the event-store family**, `a_fixture_that_trails_its_own_appends_can_settle`.
   Where the fixture declines `READ_YOUR_OWN_WRITES`, it appends one event, settles, and fails
   unless the answer is `Settled::Visible`. Where the fixture supports the capability it asks
   nothing, as CF-42 requires.
2. **CF-46 is minted `[PROVISIONAL]`** and states it.
3. **CF-42 keeps its frozen text.** The read-back rules still skip and still name the fixture's own
   reason, so a reader of the run sees which rules did not run beside the one that failed.

## What this changes for CF-42's named case

CF-42 names what would reopen it: a read replica with no view of the primary's `xmin`, whose
fixture "could only keep the provided body, and 83 rules would skip against it rather than run".
Today such an adapter passes. Under CF-46 it fails. That is the point of the change, since a store
nobody can check on most of the contract has not been shown to meet it, and it is also why this is
the owner's to accept: it narrows what the frozen clause leaves room for.

Two accepted texts say otherwise today, and accepting this means accepting that:

- CF-42 says a declining fixture "MAY override `Fixture::settle_frontier`". For a fixture that
  wants a green run, CF-46 makes that a MUST.
- [ADR-0099](0099-a-declining-fixture-settles-the-frontier.md) says such a fixture goes
  "to green with 83 stated skips until it overrides the method". It now goes to 83 or more skips
  and one failure.

CF-42 also counts the rules that fail a store reading nothing it wrote as 19. This rule makes it 20,
and the frozen text keeps its number.

## Alternatives that lost

- **Each read-back rule fails instead of skipping.** CF-42 obliges the skip, and more than eighty
  failures with one cause hide the cause.
- **A check the suite macro emits beside `every_declined_capability_is_stated_by_this_fixture`.**
  That check is synchronous because it reads constants. A settle is I/O, and only the emitter knows
  the runtime that can drive it: a Postgres fixture outside `tokio` panics.
- **Say it in the adapter guide only.** The guide already says it, and a green run says otherwise.

## Costs

It can turn an outside adapter red, which is why a new rule is a minor of
`happenstance-testkit` and the crate is pinned exactly. No fixture in this workspace fails it.

## Door

One-way once released, in the sense that removing a rule reads as lowering the bar. The rule itself
is one function and one line in the registry.
