---
id: kb-decision-0132
title: The typed layer has a tracing feature, off by default, that records no personal data
kind: decision
status: accepted
authority_tier: decision
adr_id: ADR-0132
reversibility: medium
phase: 21
supersedes: null
superseded_by: null
summary: >-
  Accepted by the owner on 2026-12-31, for #606. ADR-0070 point 5 declined tracing at the typed
  layer. This supersedes that one clause, so supersedes stays null and kb-decision-0070 stays
  accepted. happenstance gains an optional feature named tracing, off by default, over one optional
  dependency. It puts a span round each command, each append, each run and each chunk, and an event
  at each committed chunk and each append that will be decided again. A field is a count, a position
  or the projection's name, never a payload, a tag, a query, metadata or an error's text. A span is
  attached to a future and never entered by hand. The contract crate, the adapters and the ports do
  not change.
depends_on:
  - kb-decision-0070
  - kb-decision-0001
related:
  - kb-decision-0074
source_paths:
  - crates/happenstance/src/trace.rs
  - crates/happenstance/tests/tracing_spans.rs
  - crates/happenstance/Cargo.toml
last_reviewed: 2026-12-31
---

# The typed layer has a tracing feature, off by default, that records no personal data

**Accepted by the owner on 2026-12-31, for #606**, with `tracing` as an optional dependency. It
supersedes one clause of ADR-0070's point 5, "`tracing` spans are declined at this layer". The rest
of that point stands: the checkpoint is the API, and there is no callback and no second entry point.

## Context

ADR-0070 gave two reasons. The dependency would have been the workspace's first, which was a larger
decision than the runner's surface. And it would have made a sentence of the specification false,
that the runner "writes nothing anywhere, logs nothing".

The first has been taken: this is that decision. `sqlx` already brings `tracing` into the lock
file, so it adds no node there. It does add one to an application on SQLite that turns the feature
on, and nothing to one that does not.

The sentence was about skips. PS-27 asks that a skipped event be recorded and not swallowed, and the
note was saying the runner does not turn that record into a log line. That is still so with the
feature on, and the note now says it that way.

What changed is the need. An operator cannot see a command retrying, or tell a long rebuild from one
that hangs, without polling a second handle's checkpoint.

## Options

1. **An optional feature, off by default (chosen).**
2. **A dependency every build has.** `tracing` is cheap when nobody listens. It is still a crate in
   every consumer's graph, in `wasm32` builds too, for something many will not use.
3. **A callback, ADR-0070's `run_projection_observed`.** A second entry point for each runner and
   each command door. It would have to invent the levels, the nesting and the context that `tracing`
   subscribers already have.
4. **Nothing.** The checkpoint stays the only signal.

## Decision

1. **The feature is `tracing`, on `happenstance` alone.** Not in the defaults. The contract crate,
   the adapters and the ports do not change.
2. **Spans** `commit` and `append` at debug, `run_projection` and `chunk` at info. **Events**
   *append refused, deciding again* at debug and *chunk committed* at info. The guide's
   production page lists their fields.
3. **A field is a count, a position or the projection's own name.** Never a payload, a tag, a query,
   metadata or an error's text, because any of those may be personal data and a log is hard to erase
   from. A test fails if one appears.
4. **A span is attached to a future and never entered by hand.** An entered guard held across an
   `.await` would claim whatever the executor ran meanwhile, and would make the future `!Send`,
   which ADR-0001 forbids on the `Send` flavour. A test fails if a neighbour's line lands inside.
5. **One control flow.** `trace/on.rs` and `trace/off.rs` hold the same names and one is compiled,
   so the loops carry no `#[cfg]`.
6. **What semver covers.** The feature's name does. The names, levels and fields may change in a
   minor release, with a changelog entry, as message text may.

## Costs

- One optional dependency, whose minimum version the workspace now states.
- The feature is one more bit in the feature powerset the gate checks.
- The span of a store's own work, such as a SQL statement, is the adapter's to add, and none does.

## Flip

- An operator needs a signal that a subscriber cannot give, such as stopping a run from inside it.
  ADR-0070's callback is then the answer, beside this one.
- `tracing` 0.1 is replaced by a release this workspace cannot take without breaking a subscriber.
