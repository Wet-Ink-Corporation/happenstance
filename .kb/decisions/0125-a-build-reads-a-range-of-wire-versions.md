---
id: kb-decision-0125
title: A build reads a range of wire versions, and a newer one parks the edge
kind: decision
status: proposed
authority_tier: decision
adr_id: ADR-0125
reversibility: low
phase: 21
supersedes: null
superseded_by: null
summary: >-
  Proposed 2026-12-31 for #574; the owner has not ruled on it. Every build of happenstance-sync
  accepts exactly one format version, so every device and hub has to be upgraded at one moment,
  which a device that is offline cannot do. Proposed: a build states the range it reads,
  OLDEST_FORMAT_VERSION to FORMAT_VERSION; a request is answered in the version it was sent in; the
  answering side is upgraded first; and from 1.0.0 the oldest version rises only in a major. A
  version newer than the build is class Park, not Stop, because the message is sound and decodes
  once this side is upgraded. An older one stays Stop. Mints WF-13 PROVISIONAL and widens what
  SY-36's park class is used for. The range today is version 3 alone, whose bytes are recorded
  from the published 0.8.0. Rejected: a support window counted in months, negotiating a version
  per connection, and reading version 2 again.
depends_on:
  - kb-decision-0016
  - kb-decision-0097
  - kb-decision-0104
related:
  - kb-decision-0026
  - kb-decision-0066
  - kb-decision-0107
source_paths:
  - crates/happenstance-sync/src/wire.rs
  - crates/happenstance-sync/src/wire/codec.rs
  - crates/happenstance-sync/tests/wire_versions.rs
  - spec/SPECIFICATION.md
last_reviewed: 2026-12-31
---

# A build reads a range of wire versions, and a newer one parks the edge

**Proposed on 2026-12-31. The owner has not accepted it.** The change that implements it is in the
same pull request, which stays open until the owner has decided.

## Context

WF-8 puts a format version on every message and makes a receiver refuse one it does not implement.
It does not say how many versions a receiver implements, and the answer so far has been one.
Versions 1 and 2 were each replaced outright, and the 0.6 upgrade guide told a deployment to stop
replicating, upgrade every peer, and start again.

A device that is offline cannot take part in that. It comes back holding facts no other peer has,
speaking a version its hub has stopped reading. The refusal is class `Stop`, whose remedy is
"authorisation or configuration", though `WireError`'s own documentation said the bytes could be
parked and retried after an upgrade.

No format change is planned. The reason to decide now is that 1.0 fixes what an old peer may rely
on, and a promise made after the first change comes too late for the peers it was meant for.

## Decision

1. **A build states the range it reads.** `OLDEST_FORMAT_VERSION` to `FORMAT_VERSION`, both public.
   A version outside it is refused whole, before anything in the message is decoded, as WF-8 says.
2. **A request is answered in the version it was sent in.** Reading an old request buys nothing if
   the answer is one the old peer refuses.
3. **The answering side is upgraded first.** A build sends its newest version, so a device upgraded
   ahead of its hub is refused until the hub catches up. A hub upgraded ahead of its devices serves
   all of them.
4. **From `1.0.0`, `OLDEST_FORMAT_VERSION` rises only in a major.** Every 1.x build reads what every
   other 1.x build at or below its version wrote. Before `1.0.0` it may rise in a breaking release,
   with a changelog entry.
5. **A version newer than the build is `Park`; one older than the range is `Stop`.** The first
   message is sound and this side will read it once it is upgraded. No later build of this side
   reads the second.

This mints WF-13 `[PROVISIONAL]`. It changes no frozen text. SY-36 describes `park` as an event
that can never land on this peer. WF-13 puts a second refusal in that class, because the remedy the
runner applies, hold it and report it, is the right one. The edge does no more I/O until an
operator builds it again, which upgrading the process does.

## Evidence

`crates/happenstance-sync/tests/wire_versions.rs` holds the four messages at version 3 in postcard
and JSON, written by a program that depended on `happenstance-sync` 0.8.0 from crates.io. This
build decodes them, encodes the same bytes, and answers the two requests in version 3. The tests
walk the range, so raising `FORMAT_VERSION` fails them until the new version is recorded, and the
old recordings stay as what a deployed peer still sends.

What this does not show is a build that reads two versions. None exists, because the messages have
one shape. That is the clause's falsifier.

## Alternatives that lost

- **A window in months.** Friendlier to delete code under, and unanswerable for an offline device:
  it does not know the date its hub dropped it. A major release is an event an operator chooses.
- **Negotiating a version per connection.** ADR-0097 §3 rejected it. The one-shot HTTP peer has no
  connection to negotiate on.
- **Reading version 2 again.** It was sent by 0.4.4 to 0.5.1, and its messages have no `responder`,
  which the runner's incarnation check reads (ADR-0104). There is no value to fill in that is true.
- **`Stop` for both directions, with the variant telling them apart.** That is what shipped. The
  class is what a runner reads, and an HTTP client sees only the class.
- **`Transient` for a newer version.** It would retry against a build that cannot change while it
  runs.

## Costs

A 1.x that changes a message keeps the old shape's decoder, and an encoder for its answers, until
2.0. The range is one version wide today, so nothing is carried yet.

## Door

One-way once released: an older peer relies on the range the day it is published.
