---
id: kb-decision-0130
title: An edge passes over a write group the far side sent it, narrowing SY-27
kind: decision
status: accepted
authority_tier: decision
adr_id: ADR-0130
reversibility: medium
phase: null
supersedes: null
superseded_by: null
summary: >-
  Accepted 2026-12-31 for #603, on the owner's choice "Allow the skip". It NARROWS the frozen SY-27
  with one sentence: an edge MAY pass over a write group whose every event the far side sent it on
  this edge. runner::Edge remembers the latest events it pulled and no longer pushes them back,
  which was (N - 1) / N of the traffic of N equal devices on one hub. The evidence is the far
  side's own answer, never an event's origin. No signature, message or stored format changes.
depends_on:
  - kb-decision-0107
  - kb-decision-0123
  - kb-decision-0124
related:
  - kb-decision-0027
  - kb-decision-0098
source_paths:
  - crates/happenstance-sync/src/runner.rs
  - crates/happenstance-sync/src/runner/echo.rs
  - crates/happenstance-sync/src/runner/run.rs
  - crates/happenstance-sync/tests/runner/passed_over.rs
  - crates/happenstance-sqlite/tests/pruned_replica.rs
  - spec/SPECIFICATION.md
last_reviewed: 2026-12-31
---

# An edge passes over a write group the far side sent it, narrowing SY-27

**Accepted on 2026-12-31 for #603.** The owner was shown the sentence below and chose "Allow the
skip". No long-form record exists; this atom is the record.

**This record narrows a `[FROZEN]` clause, SY-27.** The clause says a peer MUST offer its
counterpart every event it holds. An edge that does not hand back what it was just given breaks
those words.

## Context

An edge pulls from the far side and pushes its own log, and what it pulled is in its log. The far
side skips an event it holds (SY-11), so the echo is harmless. It is not free. Devices around one
`MemorySyncPeer`, each writing 10 events a round for 20 rounds and syncing after every round:

| Devices | New events | Events pushed | Of which echo | A new device then joins: pulls / pushes back |
|---|---|---|---|---|
| 1 | 200 | 200 | 0 | 200 / 200 |
| 2 | 400 | 800 | 400 (50%) | 400 / 400 |
| 3 | 600 | 1,800 | 1,200 (67%) | 600 / 600 |
| 5 | 1,000 | 5,000 | 4,000 (80%) | 1,000 / 1,000 |

Each echoed event also costs a Durable Object an insert, a delete and a position. ADR-0123 already
passes over an echo when it is over the far side's limits, because a push of that one is refused.

## Options

1. **Remember what this edge pulled, and pass over it** (chosen). Needs no message change, and
   loses nothing the far side did not just show it holds.
2. **Filter by origin.** Smaller, and wrong: a store can lack an event it minted, after a restore,
   and this withholds exactly that event.
3. **Ask first.** Send identities, then the events the far side lacks. Needs a new message, and a
   second round trip on every push that has something new in it.
4. **Leave it.** Correct, and the cost grows with the number of devices.

## Decision

1. SY-27 gains: "An edge MAY pass over a write group whose every event the far side sent it on this
   edge."
2. `runner::Edge` does. A local group made only of events it pulled on this edge is not pushed, and
   the confirmation watermark moves past it.
3. A group that gained a local compensation (SY-2) is pushed whole. An identity the ingest reported
   as diverged (SY-42) is not remembered, because the local event under it is one the far side
   lacks.
4. The memory is in the edge and dies with it. It holds at least the latest 8,192 events and at most
   16,384. The identities alone are about 400 KB, and the sets that hold them take more. Past that the oldest are forgotten, pushed and skipped. ADR-0123's
   oversized groups are kept apart, and the cap does not reach them.

## What acceptance changes

SY-27 gains the sentence and a pointer here. Its rule stays, and binds the peer: a `SyncPeer` that
withholds an event from a pull or drops one from a push still fails
`round_trip_preserves_the_whole_log`. The permission is held to its bounds by
`crates/happenstance-sync/tests/runner/passed_over.rs`, which names a wrong runner for each: one that
echoes, one that filters by origin, one that remembers a reused identity, one that drops a
compensation, and one that confirms an echo ahead of the push it lies behind.

## Costs and consequences

- One case is weaker. A far side that sends an event, loses it, keeps its store identity, and does so
  before the edge's watermark has passed that event, is not handed it back. That is usually the same
  step, and several steps when a local backlog or a failing push lies in front. Before this it was
  handed back in that window, and in no other: an event already acknowledged is not offered again
  either. A far side restored under a new
  identity stops the edge, as before (SY-34), if it names its store on its answers (ADR-0104). One
  that does not name it is in the weaker case.
- A run used to be kept going by the echoes it pushed. An edge resumed from a token older than what
  the local store holds now reads pages it holds and pushes nothing, so `Edge::run` reads on past
  them until it has once reached the far side's end, where before it did so only for an edge with no
  token. The bound of 1,024 such pages a run is unchanged.
- An edge resumed from a token does not know what came before the token, so it pushes those echoes
  as it always did. So does an edge whose local store holds events, got over another edge, that this
  far side has and has not sent here yet.
- An edge that has already reached the far side's end once can end a run early. If the local store
  got a page of the far side's events over another edge, that page is ingested as nothing new and
  pushed as nothing, and a far side that answers `Waiting::Unknown` gives no count to go on. Its old
  echo push kept the run going. Nothing is lost, because the next run starts behind that page.
- The pull is not covered. A far side still sends a device its own events back, because it does not
  know who is asking, and a filter named by the caller is what SY-27 forbids.
- The Durable Object's insert before the duplicate check stays, as ADR-0098 has it: the write
  decides, and ADR-0124 compares the staged row with the held one.
- `Stepped::pushed` and `SyncStatus::pending` count fewer events. An application that read `pushed`
  as "events exchanged" sees a smaller number.

## What would make this wrong

A far side that answers a pull with an event it does not durably hold, or one that loses events and
keeps its identity as a matter of course. The remedy is to stop remembering, which is one method.
