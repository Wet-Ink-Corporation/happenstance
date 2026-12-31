---
id: kb-decision-0123
title: A pull sends a write group over the declared limits whole and alone, and SY-41 is minted provisional
kind: decision
status: accepted
authority_tier: decision
adr_id: ADR-0123
reversibility: medium
phase: null
supersedes: null
superseded_by: null
summary: >-
  Accepted 2026-12-30 for #565, on the owner's choice "Send it alone" from three options. A peer
  that meets a write group over its declared PeerLimits at the head of a pull sends it whole, in a
  batch of its own, instead of answering with an empty batch and an unmoved token for ever. It
  AMENDS the prose of the frozen SY-37, which described that stall as allowed; SY-37's own MUSTs
  are unchanged. It mints SY-41 [PROVISIONAL]. The wire is unchanged, no signature in
  happenstance-sync changes, and the default PeerLimits stay. The limits still bind a push, so
  runner::Edge now passes an oversized group it pulled from its peer rather than offering it back
  and parking.
depends_on:
  - kb-decision-0107
  - kb-decision-0105
  - kb-decision-0097
related:
  - kb-decision-0026
  - kb-decision-0106
source_paths:
  - crates/happenstance-sync/src/memory.rs
  - crates/happenstance-sync/src/store_peer.rs
  - crates/happenstance-sync/src/runner.rs
  - crates/happenstance-sync/src/runner/echo.rs
  - crates/happenstance-neon/src/event_store/sync_peer.rs
  - crates/happenstance-sync-testkit/src/sync_suite/rules/oversized.rs
  - crates/happenstance-sync-testkit/tests/wrong_oversized.rs
  - spec/SPECIFICATION.md
last_reviewed: 2026-12-30
---

# A pull sends a write group over the declared limits whole and alone, and SY-41 is minted provisional

**Accepted on 2026-12-30 for #565.** The owner was shown three options and the clause's text, and
chose "Send it alone". The edits under "What acceptance changes" bind. No long-form record exists;
this atom is the record.

**This record amends a `[FROZEN]` clause, SY-37, in its prose.** That prose said a group no
budget can admit "can hold that pull empty". The clause's two MUSTs do not move.

## Context

A pull hands back whole write groups (SY-39, SY-30) up to the peer's `max_batch_events` and
`max_batch_bytes`: 128 events and 65,536 bytes by default. An ordinary append on the far side's own
store answers to that store's ceilings instead: 256 events for SQLite and Postgres, 1,024 for the
Durable Object. `MemorySyncPeer`, `StoreSyncPeer` and `NeonSyncPeer` all ended the page in front of
a group that did not fit, so at the head of a page they answered an empty batch and the token they
were given.

Reproduced on two SQLite files through `runner::Edge` and a `StoreSyncPeer`, all defaults:

| One append on the hub | The device |
|---|---|
| 128 events of 1 byte; 1 event of 65,536 bytes | holds it |
| 129 events of 1 byte; 1 event of 65,537 bytes; 2 events of 40,000 bytes | holds nothing, then or later; every step `Ok`, state `Running`, no failure recorded |

The existing suite passed all three peers, because no push can put such a group on the far side.

## Options

1. **Send it whole and alone** (chosen). No format change and no new call: a page may exceed the
   declared budget by one write. The receiver holds what the far store held in one append.
2. **Fail the pull with a class.** Loud, and the device still never gets the events: an append that
   was legal on the hub ends replication until someone rewrites history.
3. **Cut the group across pages.** Keeps every page in budget, and needs a continuation on the wire
   (a format version, ADR-0097) and a receiver that stages a partial group, or it breaks SY-2.

Raising the default limits is not a fix. Any finite limit has a store above it. It is also harmful
alone: with `max_batch_events` at 1,000, an append of 256 and one of 1 share a page, SQLite refuses
the 257 events in one ingest call, and the edge parks.

## Decision

1. A pull never answers with an empty batch while a write group lies past the token it returns. It
   sends the next group whole, alone if it is over the declared limits, or fails with a class other
   than `Transient`. The three peers take the first arm.
2. The declared limits still bind a push (SY-18). The defaults do not change; #591 owns whether
   they should, and the response-size cost on a Durable Object is #566's.
3. **`runner::Edge` does not offer such a group back.** It pushes everything its log holds, which
   includes what it pulled, and a peer skips what it already has. A group over the limits is
   refused before it is looked at, so an edge that received one parked on its next push. It now
   remembers, in memory, the oversized groups its peer sent it, and moves its push watermark past
   them. A rebuilt edge that has not yet caught up with its peer defers an oversized group it does
   not recognise until it has, and `Edge::run` reads on, up to 1,024 quiet pages, until it can
   tell. One written locally is still offered, refused, and parks the edge
   where the status shows it.

## What acceptance changes

- **SY-37**'s prose stops describing the stall as allowed, and its rule note points at SY-41's.
- **SY-41** is new: "A peer MUST NOT answer a pull with an empty batch while a write group lies
  past the token it returns. It MUST send the next group whole, alone if it is over the declared
  limits, or fail with an error that states its class."
  Rule: `a_pull_never_stalls_behind_an_oversized_group`. Cases: E2E-35, E2E-36.

## Costs and consequences

- A caller must be able to hold one far-side write at once, whatever it declared. An `Exchange`
  that caps a reply must size the cap for that, and must not class its refusal `Transient`.
- The fix is on the serving side: a hub that has not been upgraded still stalls an upgraded device.
- `SyncFixture::{OVERSIZED_GROUP, land_oversized}`, `Landed` and `land_in_store` are new and
  additive in `happenstance-sync-testkit`. The rule can turn a passing peer adapter red, which is a
  minor for that crate and why its consumers pin it exactly. A fixture silent on the capability
  fails the mounted declension check.
- An edge restored with a saved token, over a peer whose oversized group it already holds, has no
  memory of who sent it. It parks, as before; rebuilding it without the token lets it relearn.
- An oversized group that landed with a compensation from the edge's own merge rule is offered
  and parks the edge, because the far side lacks the compensation. The remedy is larger limits on
  the far side.
- The remembered identities cost 24 bytes an event. An edge restored at a watermark pulls the far
  log from the start and keeps those below the watermark for its life.

## What would make this wrong

A peer that can neither carry a store's largest group in one answer nor fail a pull with a class;
or a caller that cannot hold one group over the limits it was told. The remedy then is option 3.

## Freeze condition

SY-41 stays `[PROVISIONAL]` until its rule is green, not declined, on the Durable Object (host and
`workerd`), live Postgres and live Neon, and has been through a release without the falsifier.
