---
id: kb-decision-0124
title: An ingest that is offered different content under an identity it holds reports it, and does not refuse it
kind: decision
status: accepted
authority_tier: decision
adr_id: ADR-0124
reversibility: medium
phase: 21
supersedes: null
superseded_by: null
summary: >-
  Accepted by the owner on 2026-12-31, for the second half of #572. A device that is put back past
  events it has synced, and then appends, gives two events one identity. Each side of the edge then
  skips the other's event as a re-delivery and the edge reports itself synced. Decided: ingest
  compares an event it skips with the one it holds, and reports every identity whose content
  differs, on both sides. It still skips the event, so SY-1 and SY-11 stand as frozen, no edge is
  wedged, and later events keep syncing. Refusing the call instead would halt the edge with no
  remedy, because a re-mint does not change events already in the log. Mints one provisional clause.
depends_on:
  - kb-decision-0098
  - kb-decision-0110
related:
  - kb-decision-0107
source_paths:
  - experiments/reused-identity/README.md
  - crates/happenstance-sync/src/ingest.rs
  - crates/happenstance-sync/src/runner/watermark.rs
  - spec/SPECIFICATION.md
last_reviewed: 2026-12-31
---

# An ingest that is offered different content under an identity it holds reports it, and does not refuse it

**Accepted by the owner on 2026-12-31, for #572.** Proposed 2026-12-30. Nothing in it was built when
it was accepted; SY-42 enters the specification with its rule. It follows ADR-0122, the durability
half of #572. ADR-0123 and clause SY-41 belong to #565.

## Context

An event's identity is its store's id and the position it was given there. A device whose file goes
back to an earlier state, and which then appends, gives a used position to a new event. A power cut
could do that until ADR-0122. A restored backup still can, whenever the re-mint VT-6 requires is
missed, or a device appended before its next sync.

`experiments/reused-identity` runs the case over SQLite stores:

```text
device: Base@1  AfterRestart@2  Later@3
hub:    Base@1  LostTail@2  Later@3
edge synced = true, device skipped 2, failure reported = false
```

The device and the hub now disagree about event 2 for good, and nothing says so.

SY-38 does not reach it. That clause refuses an event that claims the store's own identity and is
**not** held. Here the identity is held, by the wrong event. The specification says as much under
SY-38 and leaves it to the re-mint.

**Both sides are already handed what they need.** In the same run the hub is offered `AfterRestart`
while it holds `LostTail`, and the device is offered `LostTail` while it holds `AfterRestart`. The
second holds for an edge restored from its watermark alone, which reads the far side from its
start. An application that kept its pull token outside the file that went back is not offered
`LostTail` again. Then only the hub's side sees the clash, when the device pushes.

## Options

1. **Report it and skip it (recommended).** The event is not written and the call succeeds, as now.
   The result also names every identity whose content differed.
2. **Refuse the whole call**, class `Stop`, as SY-38 does. This is what #572 suggested. It would be
   a third exception to the frozen SY-1, and it has no remedy: a re-mint gives *new* events a new
   identity and leaves the events already in the log as they were, so the same batch would be
   refused for ever. Everything after it would stop syncing, over one event.
3. **Write the second event under a new identity.** The receiver would mint an identity for a fact
   it did not decide, each side would do it independently, and a re-delivery would do it again.
4. **Prevention only.** ADR-0122 and the re-mint. Neither helps a device that has already diverged,
   or an operator who forgot, and neither would ever tell anyone.

## Decision

1. When ingest skips an event because it holds that identity, it compares the event with the one it
   holds: type, payload, metadata, tags and recorded time.
2. If any differs, the event is still skipped, and the result names its identity. **Every** such
   identity is reported, not the first or a count, because the application needs them to act.
3. The runner carries the report on what a step returns and on the edge's status. The edge stays
   running and still counts as caught up; the report is separate from both.
4. An identity recorded as removed (SY-40) is not compared, because its content is gone.
5. The comparison happens inside the write, under the same lock or statement as the skip (VT-8).

**What an application does with it.** On the device, it reads the event it holds under that
identity and appends it again. The copy gets a fresh identity and syncs. The other side's event
stays where it is, for a person or a rule to weigh.

**The proposed clause, SY-42, provisional:**

> An ingest that is offered an event whose identity the store holds, and whose content or recorded
> time differs from the event held, MUST skip it, and MUST report that identity to its caller. It
> MUST NOT refuse the call for it.

No frozen clause changes. SY-1 requires a store to append what it does not hold, and it holds this
identity. SY-11 requires a re-delivery to be a no-op with no error, and the log is untouched. The
paragraph under SY-38 that calls this case undetectable gains a pointer.

### What acceptance changes

- `Ingested` and what a runner step returns gain the list. `Ingested` is `Copy` today and could not
  stay so, which breaks a caller that relies on it. **The exact public shape goes to the owner with
  the implementation**, and belongs before `1.0.0-rc.1`.
- No wire message changes, because the device finds out from its own
  pull, unless it kept its token as above. Carrying the report back on the push would cover that
  case, and would change a wire message; it is left out until someone needs it.
- SQLite, Postgres, Neon, the Durable Object and `MemoryIngestStore` each compare inside the write.
- One rule in `happenstance-sync-testkit`, with these wrong stores: one that skips in silence (what
  ships today), one that refuses the call, one that reports only the first, and one that reports a
  true re-delivery.

## Costs

- **One indexed read for every event skipped.** An edge restored from its watermark re-reads
  the far side's log, so this is the common path and not a rare one. On SQLite, 10,000 held events of 200 bytes took
  14 ms to offer again, and comparing them took 22 ms more, about 2 µs an event.
- On the Durable Object each comparison is a billed row read.
- A store that alters what it keeps, such as one that rounds the recorded time, would report every
  re-delivery. The rule catches that.

## Flip

- A deployment that would rather stop than run with a known divergence. It can stop on the report.
- The extra read costing too much on an adapter that bills for rows. Neither the Durable Object nor
  Neon was measured.
