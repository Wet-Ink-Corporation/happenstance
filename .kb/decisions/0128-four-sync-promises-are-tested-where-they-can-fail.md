---
id: kb-decision-0128
title: Four sync promises are tested where they can fail
kind: decision
status: proposed
authority_tier: decision
adr_id: ADR-0128
reversibility: high
phase: 21
supersedes: null
superseded_by: null
summary: >-
  Proposed 2026-12-31 for #535, on the direction the owner gave there on 2026-12-30; the owner has
  not accepted this text. SY-9, SY-13, SY-26 and SY-35 are FROZEN and each named a conformance rule
  that could not be written as described. All four promises stay word for word. SY-13 is tested on raw
  request bytes with its tags out of order, against a server that hashes them. SY-35 is tested by a
  new peer rule, undecodable_bytes_survive_the_peer, and its claim to be enforced statically is
  dropped. SY-9 and SY-26 are ordinary tests of the port crate, because no peer adapter can break
  either one alone.
depends_on:
  - kb-decision-0107
related:
  - kb-decision-0108
  - kb-decision-0114
source_paths:
  - spec/SPECIFICATION.md
  - crates/happenstance-sync/tests/runner/promises.rs
  - crates/happenstance-sync-testkit/src/sync_suite.rs
  - crates/happenstance-sync-testkit/tests/wrong_peers.rs
last_reviewed: 2026-12-31
---

# Four sync promises are tested where they can fail

**Proposed on 2026-12-31. The owner has not accepted it.** The direction is the owner's, given on
#535 on 2026-12-30: keep all four promises, and test each one in a way that works.

## Context

Four `[FROZEN]` clauses name a rule in `happenstance-sync-testkit` that nobody wrote. #535 found that
none can be written as its clause describes. A rule in that crate judges a peer adapter, so it needs an
adapter that could be wrong and an input that shows it. Each of the four lacks one or the other.

| Clause | Why its rule could not be written there |
| --- | --- |
| SY-9 | It forbids a role on the port. A peer adapter cannot add one, so every adapter passes. |
| SY-13 | Its input is a push with tags out of order. `Tags` sorts itself in memory, so no `PushBatch` can hold one. |
| SY-26 | It forbids a parent field on the event. No adapter can add one, so every adapter passes. |
| SY-35 | It asked that every rule of four families run on undecodable payloads, and said the suite "will not compile a fixture that needs to decode". Nothing in the suite does that. |

## Decision

No normative sentence changes. Only the `Rule:` lines do, and one phrase of SY-35's *Rejects*.

1. **SY-13** keeps its rule's name. The test sends one push to `serve_sync` twice as raw bytes, the
   second time with the tags swapped, and requires a skip. Its wrong implementation is a server that
   takes identity from the request's bytes, and the test file shows it storing the event twice.
2. **SY-35** names a new peer rule, `undecodable_bytes_survive_the_peer`: data and metadata that are
   not UTF-8 come back byte for byte. `KeepsPayloadsAsText`, a peer that stores payloads as text,
   fails it and passes every other rule. The word *statically* goes.
3. **SY-9** and **SY-26** keep their rules' names and become ordinary tests in `happenstance-sync`.
   Each shows the promise working. Each clause now says plainly that no adapter can break it alone.

SY-13's, SY-9's and SY-26's tests are in `crates/happenstance-sync/tests/runner/promises.rs`.

## What this does not claim

- SY-35's rule sees a peer whose reading of a payload shows in what it hands back or refuses. A peer
  that decodes where it can and stores the bytes it was given passes. So does an application whose own
  merge rule reads a payload; no suite of this workspace runs that code.
- SY-9's and SY-26's tests would keep passing if the port gained a role or the event a parent field.
  What holds those two is this specification, and a public API review that reads it.

## Rejected

- **Demoting the four to prose.** Each says something an adapter author or an application relies on,
  and all four now have a test: SY-13 and SY-35 one that a real mistake fails, SY-9 and SY-26 a
  working example.
- **Undecodable payloads in every rule of the peer family.** One rule that isolates the mistake says
  more when it fails than a family that is red throughout, and a family-wide change would give every
  failure two possible causes.
- **A compile-time check that SY-26's field is absent.** A test that names a field which does not
  exist checks one spelling of it.

## Consequences

`undecodable_bytes_survive_the_peer` can turn a passing peer red. A new rule is a minor of
`happenstance-sync-testkit`, which a consumer pins exactly. #458's list of unwritten sync rules is empty.

## What would reopen it

- A peer adapter that is shown to break SY-9 or SY-26 with the port as it is. That clause then gets a
  conformance rule.
- A real peer that cannot carry bytes that are not UTF-8.

## Door

Two-way. The rule can be withdrawn and the lines reworded by another record.
