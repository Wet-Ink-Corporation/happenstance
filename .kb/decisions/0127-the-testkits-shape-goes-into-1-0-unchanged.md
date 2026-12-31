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
  that its rule refuses to see declined. Three gaps are real, and all are filled without a break: an
  emitter that takes the caller's attributes, an ignore reason among them; a failure that points at
  the rule and not at a helper; and a clause named in every failure message. None gates
  1.0.0-rc.1. Rejected: one failure type for both testkits, replacing the emitter names before 1.0,
  and removing SECOND_HANDLE.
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
meets, and a fifth point about where a failure is reported, which belongs with the first. Each is cheap to change today and a major release of a testkit after 1.0, so each needs a
yes or a no before `1.0.0-rc.1`, and "no" has to be written down to count.

The test applied to each is the same. What can an adapter author not do today, and would fixing it
later need a break?

## Decision

### 1. Event-store rules panic, sync rules return a `Violation`: keep both

In the event-store family a rule's assertions are `assert!`, and a failure gives libtest the
message, a source line and a backtrace. A sync rule returns `Result<RuleOutcome, Violation>`, and
the emitter's test function returns it, so libtest prints the clause and the message. A `Violation`
carries no location.

An adapter author writes the same thing either way, one macro and a fixture, and reads a red test
with the rule's name on it. The difference reaches two people: the author of a hand-written emitter,
and a harness that runs rules by name where a panic cannot be caught.

**The second is a real cost, and this repository pays it.** Under `panic = "abort"` a failing rule
traps the wasm instance, and the request waiting on it hangs. `harness/workerd` had to build a relay
that hands the message to JavaScript before the trap, and an entry point in JavaScript to race it
(`harness/workerd/README.md`, *Why the entry point is JavaScript*). An outside harness for the same
kind of runtime has to do that again. The sync family needs none of it for a failed rule.

Making them one goes one of two ways. Returning a `Violation` from the event-store rules changes the
return type of a hundred published functions and loses the source line, unless `Violation` learns to
carry one. Panicking in the sync rules gains a line and puts panics into a library the house
standard keeps free of them, and gives the relay a second family to serve. The first is the better
direction if one is ever taken. It is not proposed now, because the one harness known to need it has
its relay, and the change touches every rule in the suite.

**The line is often the wrong one.** `append_ok` and `read_ok`, the helpers most rules append and
read through, panic at their own line and not at the rule's, so for a refused append the location
says nothing. They are private `async fn`s, and `#[track_caller]` has no effect on those on stable,
so the fix is something else: for example, a plain `#[track_caller]` function that notes its caller,
returns the future, and puts the location in the message. That would leave the call sites alone. It
is additive, and it is follow-up work.

### 2. The `emit_*` macros: keep every name, and CF-41 as frozen

There are 23 of them across the two crates, one for each family and way of running a test. ADR-0076
took the testkit's ten public and CF-41 pins them. The other 13 are the sync testkit's. They are
exported and documented, so the 1.0 promise covers them as it does any public item, but no clause
names them and no committed list holds them. A list like CF-41's for that crate is follow-up work.

**The gap is real:** no shipped emitter can write `#[ignore = "..."]`, so `happenstance-postgres`
and `happenstance-neon` hold 16 hand-copied emitters whose only difference is that line.

**An emitter can take the caller's attributes, on stable today.** A `macro_rules!` macro can put
them on the tests it writes: `emit_with!(#[tokio::test] #[ignore = "..."] ...)`. The attribute still
resolves in the caller's crate. A probe with one such macro, `#[tokio::test]` and an ignore reason
compiled and ran on stable. That closes the gap, and lets an adapter bring a runtime this crate
does not know.

It does not make the list much shorter. An async test, a blocking one and a wasm one differ in body
and not only in attribute: the wasm emitters send the skip line to the console themselves, because
`RuleOutcome::report` prints nothing there. One emitter for each of nine families in each of the
first two forms is 18, and the five families that have a wasm form today bring it back to 23.

It does not need a break either. The new emitters go beside the old names, and CF-41 says adding one
is a minor. It is more than one macro: a suite macro takes `emit = <path>` and passes it rule names
alone, so the suite and enumeration macros need new arms to carry the attributes through.

**Proposed: keep every name.** Replacing them before 1.0 would make every adapter that names an
emitter edit its tests, and would need a record that supersedes CF-41's frozen list, for a list of
about the same length.

### 3. `SECOND_HANDLE` is a `Capability` that may not be declined: keep

CF-16 makes a second handle an obligation, and the type says it could be declined. The rule
`two_handles_observe_each_others_appends` panics on a declension and quotes the fixture's own
reason. This covers every fixture trait that has the constant. The watermark family reads
`ProjectionFixture`'s and refuses a declension as well. That constant is the odd one: it is an
obligation too, and it *defaults* to declined, so that a fixture whose author never considered it
fails and says so.

The alternative is no constant at all: the trait would require `connect` to work twice and stop
there. It lost because an adapter author who cannot open a second handle then has nowhere to say
so, and meets a failure about a missing event instead of one naming the obligation. The rules that
only strengthen themselves where a second handle exists also need something to ask. The constant's
documentation already explains why it is spelled this way.

### 4. Few failure messages name their clause: change, without a break

Of the 100 functions an event-store rule body was found in, 29 name a clause in a failure message.
The rest name the behaviour, and the reader has to look the rule up in §7.2 of the specification.
A `Violation` carries its clause as a field.

Message text is not API, so naming the clause in each can land in any release. It is follow-up
work, best done from the table `cargo xtask spec-trace` already builds rather than by hand, so that
a clause that moves takes its message with it.

## What this leaves unchanged

CF-41 already describes the result for the testkit's ten emitters, so it needs no edit and no
superseding record. `RuleOutcome`
stays exhaustive, with no `Failed` variant.

## What would reopen it

- A second harness that has to run the event-store rules where a panic cannot be caught, and would
  have to copy `harness/workerd`'s relay. That is what a returned failure is for.
- A design that covers several families with one emitter, and so does shorten the list. None is
  worked out here.

## Door

One-way after 1.0: each "keep" becomes a promise the testkits' majors carry.
