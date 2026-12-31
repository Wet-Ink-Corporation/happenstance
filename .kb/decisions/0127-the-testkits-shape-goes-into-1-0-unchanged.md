---
id: kb-decision-0127
title: The testkits' shape goes into 1.0 unchanged, and what is missing from it is additive
kind: decision
status: proposed
authority_tier: decision
adr_id: ADR-0127
reversibility: low
phase: 21
supersedes: null
superseded_by: null
summary: >-
  Proposed 2026-12-31 for #576; the owner has not ruled on it. The 0.9.0 audit named four points in
  the two testkits' public shape that are cheap to change before 1.0 and a break after it. Proposed:
  keep all four. Event-store rules go on panicking and sync rules go on returning a Violation. The
  emit_* macros keep their names, and CF-41 keeps its frozen list. SECOND_HANDLE stays a Capability
  that its rule refuses to see declined. Two gaps are real, and both are filled without a break: an
  emitter that carries an ignore reason, and a clause named in every failure message. Neither gates
  1.0.0-rc.1. Rejected: one failure type for both testkits, one macro replacing the emitters, and a
  marker type for SECOND_HANDLE.
depends_on:
  - kb-decision-0066
  - kb-decision-0076
related:
  - kb-decision-0042
  - kb-decision-0113
source_paths:
  - crates/happenstance-testkit/src/contract.rs
  - crates/happenstance-testkit/src/registry.rs
  - crates/happenstance-testkit/src/suite.rs
  - crates/happenstance-sync-testkit/src/violation.rs
  - spec/SPECIFICATION.md
last_reviewed: 2026-12-31
---

# The testkits' shape goes into 1.0 unchanged, and what is missing from it is additive

**Proposed on 2026-12-31. The owner has not accepted it.** It changes no code and no clause.

## Context

Finding 4.4 of the 0.9.0 baseline audit lists four inconsistencies in the shape an adapter author
meets. Each is cheap to change today and a major release of a testkit after 1.0, so each needs a
yes or a no before `1.0.0-rc.1`, and "no" has to be written down to count.

The test applied to each is the same. What can an adapter author not do today, and would fixing it
later need a break?

## Decision

### 1. Event-store rules panic, sync rules return a `Violation`: keep both

In the event-store family a rule's assertions are `assert!`, and a failure gives libtest the
message, the source line and a backtrace. A sync rule returns `Result<RuleOutcome, Violation>`,
and the emitter's test function returns it, so libtest prints the clause and the message.

An adapter author writes the same thing either way, one macro and a fixture, and reads a red test
with the rule's name on it. The difference reaches two people: the author of a hand-written emitter,
and a harness that runs rules by name where a panic cannot be caught, which is `harness/workerd`.
That harness already runs both.

Making them one would change the return type of a hundred published functions, or give up the line
numbers in the sync family and put panics into a library that the house standard keeps free of
them. Neither buys an adapter author anything.

### 2. The `emit_*` macros: keep every name, and CF-41 as frozen

There are 23 of them across the two crates because a test attribute has to be written where the
test is: `#[tokio::test]` resolves in the caller's crate, and `macro_rules!` cannot build one macro's
name from another's. ADR-0076 took the names public and CF-41 pins ten.

**The gap is real:** no shipped emitter can write `#[ignore = "..."]`, so `happenstance-postgres`
and `happenstance-neon` hold 16 hand-copied emitters whose only difference is that line. **It does
not need a break.** An emitter that takes a reason is a new macro or a new arm beside the old one,
and CF-41 says adding one is a minor. So it is follow-up work, and does not gate the release
candidate.

### 3. `SECOND_HANDLE` is a `Capability` that may not be declined: keep

CF-16 makes a second handle an obligation, and the type says it could be declined. The rule
`two_handles_observe_each_others_appends` panics on a declension and quotes the fixture's own
reason.

The alternative is no constant at all: the trait would require `connect` to work twice and stop
there. It lost because an adapter author who cannot open a second handle then has nowhere to say
so, and meets a failure about a missing event instead of one naming the obligation. The rules that
only strengthen themselves where a second handle exists also need something to ask. The
documentation on the constant already says all of this.

### 4. Few failure messages name their clause: change, without a break

Of the 100 functions an event-store rule body was found in, 29 name a clause in a failure message.
The rest name the behaviour, and the reader has to look the rule up in §7.1 of the specification.
A `Violation` carries its clause as a field.

Message text is not API, so naming the clause in each can land in any release. It is follow-up
work, best done from the table `cargo xtask spec-trace` already builds rather than by hand, so that
a clause that moves takes its message with it.

## What this leaves unchanged

CF-41 already describes the result, so it needs no edit and no superseding record. `RuleOutcome`
stays exhaustive, with no `Failed` variant.

## What would reopen it

- A harness that has to run the event-store rules by name, cannot catch a panic, and has to go on
  to the next rule in the same process. That is what a returned failure is for. `harness/workerd`
  runs each rule in its own request and does not need it.
- A stable way for a macro to carry an attribute into the test it writes, which would let one
  emitter replace the family. That would be a new macro beside the old names.

## Door

One-way after 1.0: each "keep" becomes a promise the testkits' majors carry.
