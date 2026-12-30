---
id: kb-decision-0122
title: A SQLite store that can replicate syncs every commit
kind: decision
status: accepted
authority_tier: decision
adr_id: ADR-0122
reversibility: high
phase: 21
supersedes: null
superseded_by: null
summary: >-
  Partly supersedes ADR-0022 at section 11 only, and there only the synchronous setting, for builds
  with happenstance-sqlite's sync feature on. Section 11 chose NORMAL because losing the tail on a
  power cut is an acceptable trade for a local store. Once a peer holds a copy it is not only a
  loss: the position counter goes back with the tail, the next append reuses the lost event's
  identity, and the peer skips the new event as a duplicate, so the logs disagree for good and the
  edge reports itself synced (#572, reproduced with an unsynced ext4 image in
  experiments/synced-tail-power-cut). Decided: under sync, connection.rs sets synchronous = FULL,
  and fullfsync = ON because Apple's fsync does not empty the drive's cache. Without sync, NORMAL
  stands. Measured on one Linux host with a fast virtual disk, a single-event append goes from a
  30 to a 199 microsecond median; the cost is about one disk sync per append. Rejected: FULL for every
  build, a runtime switch at the first sync, and a sync before each push, which is cheaper but
  needs a new method on the replication port. What a hub does with one identity carrying two
  contents is not decided here.
depends_on:
  - kb-decision-0022
related:
  - kb-decision-0065
  - kb-decision-0109
source_paths:
  - experiments/synced-tail-power-cut/README.md
  - crates/happenstance-sqlite/src/connection.rs
  - crates/happenstance-sqlite/tests/migration.rs
  - references/adr/0022-append-condition-strategy.md
last_reviewed: 2026-12-30
---

# A SQLite store that can replicate syncs every commit

**Accepted by the owner on 2026-12-30.** The change that implements it is in the same pull
request (#631).

## Decision

With `happenstance-sqlite`'s `sync` feature on, every connection the crate configures runs
`synchronous = FULL` and `fullfsync = ON`. With it off, `synchronous = NORMAL` stands.

This partly supersedes ADR-0022 at §11's third pragma, in the shape ADR-0065 used for the busy
timeout. `kb-decision-0022` stays `accepted`, and `supersedes` stays `null`.

## Why

§11 rejected `FULL` on cost. Its argument was that under WAL, `NORMAL` "loses at most the tail
since the last checkpoint on power loss", and that this is the right trade for a local-first
store. That holds while the file is the only copy.

It does not hold for a device that syncs:

1. The device appends an event at position 2 and pushes it. The hub holds it.
2. The power goes. The commit was never synced, so it is gone, and `sqlite_sequence` with it.
3. The device appends a different event. It is given position 2, and so the same `EventId`.
4. The hub already holds that identity and skips the event, as SY-1 and its duplicate rule say.
5. The edge reports itself synced.

`experiments/synced-tail-power-cut` runs those steps against the shipped store. `FULL` stops them
at step 2.

## What it costs

About one disk sync per append, whatever the batch size. On the host in that experiment, a single-event
append went from a 30 µs to a 199 µs median, and a hundred-event append from 355 µs to 963 µs.
That disk is fast. On a slower one the added time is roughly that disk's sync time, which no run
here measured.

The projection store shares the setting, because both stores share one configuration path. It
pays once per committed batch.

## Alternatives rejected

- **`FULL` for every build.** A store that never replicates has no peer to disagree with, and
  §11's trade is still right for it.
- **`FULL` from the first sync onwards.** The append to protect happens before the sync that
  ships it, and the store cannot tell a runner's read from an application's.
- **One sync before each push**, leaving appends at `NORMAL`. It is the cheapest correct design:
  one disk sync per pushed batch. It needs the replication port to ask a store to make its log
  durable, which is a new promise for every adapter. It is where to go if the cost matters.
- **`FULL` without `fullfsync`.** On macOS and iOS `fsync` returns before the drive's cache is
  written, so the loss would remain on the devices most likely to run a local-first application.

## What it does not cover

- A connection the caller configured, through `new` or `open_on`. Neither sets a pragma, and
  `open_on` now says what a syncing store needs.
- A second process that opens the same file without `sync`. Its own last commits can still be lost.
- A device that lost its tail before upgrading, or a file restored from a backup without a
  re-mint. The remaining half of #572 is what a hub does when one identity carries two contents.
  That touches SY-1, which is `[FROZEN]`, and needs its own record.

## What would reopen it

A measurement on a real target where one sync per append makes an application unusable, which
argues for the sync before each push. Or a store that detects at open that it lost its tail and
re-mints, which would make `NORMAL` safe again.
