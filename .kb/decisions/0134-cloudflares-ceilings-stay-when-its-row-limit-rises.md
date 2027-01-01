---
id: kb-decision-0134
title: happenstance-cloudflare's ceilings stay where they are now that Cloudflare documents 8 MB rows
kind: decision
status: accepted
authority_tier: decision
adr_id: ADR-0134
reversibility: high
phase: 21
supersedes: null
superseded_by: null
summary: >-
  Accepted 2027-01-01 by the owner (#791). ADR-0093 carved happenstance-cloudflare's metadata
  ceiling from Cloudflare's documented 2 MB row limit, and said a change to that limit reopens it.
  Cloudflare now documents 8 MB. All four ceilings stay as they are, and 2,000,000 bytes stays the
  budget they are carved from. Raising one would change what a log may hold, and a log written at
  the higher ceiling may not sync into a store with a lower one. Nobody has asked for more room.
depends_on:
  - kb-decision-0093
related:
  - kb-decision-wi-f97418
source_paths:
  - crates/happenstance-cloudflare/src/event_store.rs
  - crates/happenstance-cloudflare/tests/fixture_contract.rs
last_reviewed: 2027-01-01
---

# `happenstance-cloudflare`'s ceilings stay where they are now that Cloudflare documents 8 MB rows

**Accepted 2027-01-01** by the owner, who chose "Merge, then finish both" when asked about #791.

## Context

ADR-0093 is "reopened by a change to the documented row limit". The limit has changed. Cloudflare's
limits page gives 8 MB as the maximum string, `BLOB` or table row size of a SQLite-backed Durable
Object, where it gave 2 MB when `wi-f97418` was decided. The local `workerd` the harness now runs
takes a row of 8 MiB too (#792), and a deployed object already did in October 2026
(`experiments/durable-object-limits/README.md`).

ADR-0093's falsifier has not happened. That needs the documented limit to fall below 1,835,520
bytes, and it rose.

## Options

- **A. Keep the four ceilings (chosen).** One row at all four is 1,835,264 bytes, which fits
  either limit.
- B. Carve new ceilings from 8 MB. It lost because a ceiling decides what a log may hold. An event
  written at a higher one may be refused by a peer or an edge store with a lower one, so sync would
  stop on it. It also takes more of an isolate's 128 MB for each event. No user has asked for it.

## Decision

A. `event_data_len`, `tags_per_event`, `events_per_batch` and `metadata_len` in
`Ceilings::DECLARED` do not change. The row budget behind them stays 2,000,000 bytes, and
`the_four_ceilings_fit_the_documented_row_limit` keeps holding the sum to it. ADR-0093 stands, and
this record supersedes nothing.

## What would flip it

An application that needs an event larger than these ceilings on a Durable Object. Raising a ceiling
then also has to say what happens when that event syncs to a store that refuses it.

## Door

Two-way. Raising a ceiling later refuses nothing that was accepted before. Lowering it again would.
