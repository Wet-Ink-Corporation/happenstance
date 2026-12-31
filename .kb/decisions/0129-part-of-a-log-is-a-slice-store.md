---
id: kb-decision-0129
title: A device that may hold part of a log syncs a slice store
kind: decision
status: accepted
authority_tier: decision
adr_id: ADR-0129
reversibility: high
phase: 21
supersedes: null
superseded_by: null
summary: >-
  Accepted by the owner on 2026-12-31, for #567. A device that may hold only part of a log syncs a slice store in full: an ordinary store the hub feeds with the writes that belong to it.
  It covers a recent window and an access boundary, the hub decides what is in a slice, and no
  device sends a query. The sync contract and the wire format do not change, so SY-27 and SY-28 stand
  and SY-29 stays renewed. A filter on the port itself is drafted here as what to build if a real
  deployment can't afford the copies.
depends_on:
  - kb-decision-0027
  - kb-decision-0107
related:
  - kb-decision-0028
  - kb-decision-0108
source_paths:
  - spec/SPECIFICATION.md
  - experiments/slice-stores/README.md
  - experiments/slice-stores/src/lib.rs
  - experiments/slice-stores/tests/slice.rs
last_reviewed: 2026-12-31
---

# A device that may hold part of a log syncs a slice store

**Accepted by the owner on 2026-12-31, for #567.** Proposed the same day. Nothing in it was built when it
was accepted, beyond the trial in `experiments/slice-stores`.

## Context

#567 names two needs. A phone needs recent months and not twenty years. One person may see one part of
an account and not another. SY-27 is `[FROZEN]`: a peer offers everything it holds, and a slice that
must not be replicated is its own store. ADR-0027 put the cost of that on the application, which had to
write a fact twice, and left a hub unable to judge across slices.

[`experiments/slice-stores`](../../experiments/slice-stores/README.md) removes most of that cost. The
hub keeps the whole log and feeds each slice store from it with the shipped runner. The application
writes each fact once, and the hub's merge rule sees every slice.

## Decision

1. **The hub keeps the whole log, and one slice store for each part that is shared.** People with the
   same access share one. The hub's own edge reads its log through a filter the hub's operator chose,
   and pulls back what devices pushed.
2. **A device syncs its slice store whole.** To the device it is an ordinary hub. SY-27 and SY-28 hold
   between the two of them as written.
3. **The hub enforces it.** The transport decides which store a signed-in person reaches. A device sends
   no query and can't widen anything, so SY-29 still has nothing to bind and stays renewed.
4. **A write crosses whole or not at all.** One event outside the slice keeps the whole write out
   (SY-30). A guard that names anything outside is dropped, because a query's tags can say what the
   slice hides.
5. **A changed slice is a new store.** Never edit what a slice store may hold. A device linked to the
   old one stops with a changed incarnation, and starts again from an empty file.

### The four questions #567 asks

- **Who enforces the scope?** The hub, by which store it serves.
- **How does a device know it has only part?** By the identity of the store it syncs with, which is the
  slice's and not the hub's. The application knows which slices it serves.
- **What does a guard mean on a device that can't see everything?** That the decision held against the
  slice. The device appends, and the hub's merge rule judges again over the whole log and answers with
  a compensation. **That answer must carry the slice's tag**, or the device never hears. A rule that
  can't tolerate being reversed has to be decided at the hub.
- **What happens when access ends?** The hub stops serving the store. What the device already holds
  stays there until the application deletes the file, and nothing in any design can take it back.
  Events not yet pushed stay on the device.

### A recent window

It is a slice that starts at a later position. It has one trap that the access boundary lacks: an order
opened before the window has only its later events on the device, so a fold over it is wrong. Choose the
window by what is still open and not only by date, which needs that fact in a tag. Removing old events
from a store that already has them is the *Next* row of the README's roadmap, and is not this.

## What it costs

- A second copy of every event in a slice, for each slice and not for each device.
- A step between the hub and the slice, so a device is one step further from the hub.
- A push has to be checked before it is ingested, because ingest never refuses (SY-1). Today the
  application does that itself, in front of `serve_sync`. A hook for it would be an addition.
- Origin positions are the hub's, so their gaps tell a device that other events exist.

## Rejected

- **Serving the filtered view directly**, with no slice store. It needs no copy. When the view widens, a
  device that was up to date misses everything below its token and is told that it is synced. It also
  breaks SY-27, because the peer names the hub's store and withholds from it.
- **A query sent by the device.** It lets a device choose its own scope, and it brings SY-29's cost
  policy and an unsound resume with it.
- **Encrypting the parts a person may not see.** The device still stores and syncs all of it, and the
  tags stay readable.

## If the copies cost too much: a scope on the port

Build this only for a named deployment, under a record that supersedes SY-27. It needs all of:

- a scope name and revision on every pulled page, which is a new wire version, so that an older device
  is refused and never holds part of a log unawares;
- a token tied to the revision. A changed revision refuses the pull as `Reseed`, which the runner
  already handles;
- a position in the token for how far the hub has *read*, not for the last event it sent;
- no store holding part of a log serving another peer;
- the round-trip rule restated over the scope, with a wrong peer that widens it in silence.

## What would reopen it

- A deployment whose slices are as many as its people, so that the copies cost more than the log.
- A real adapter on which feeding a slice store fails something the in-memory run passes.

## Door

Two-way: it changes no clause, no wire byte and no published type. The scope on the
port is one-way, and this record does not take it.

## What follows

A guide page and an example on a real store, then a decision on whether `Slice` belongs in
`happenstance-sync`. #567 closes with this record, and #716 carries them.
