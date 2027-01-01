---
id: kb-decision-0133
title: 1.0.0 also waits for a week-long run on a deployed Durable Object
kind: decision
status: accepted
authority_tier: decision
adr_id: ADR-0133
reversibility: high
phase: 21
supersedes: null
superseded_by: null
summary: >-
  Accepted 2027-01-01 by the owner (#559). ADR-0066 §8 set the soak with five conditions and no time
  floor, because nobody outside was there to find anything in it. This adds a sixth condition, for
  1.0.0 only: one deployed Durable Object runs the published candidate for seven days, growing to at
  most 300,000 events, and loses, duplicates or reorders no acknowledged event. It supersedes "no
  time floor" in §8 in part. The reason §8 gave does not reach this wait, because a program reads
  the candidate every hour of it. The run stops at 10 million rows written, and the owner reviews
  its code before anything is deployed.
depends_on:
  - kb-decision-0066
related:
  - kb-decision-0120
source_paths:
  - runbook/phases/21-one-point-oh.md
  - runbook/handover.md
last_reviewed: 2027-01-01
---

# `1.0.0` also waits for a week-long run on a deployed Durable Object

**Accepted 2027-01-01** by the owner, who chose "Test the candidate" when asked about #559. The
record was written the same night by the unattended session the owner authorised.

## Context

ADR-0066 §8 lets `1.0.0` follow the candidate as soon as five conditions hold, with no time floor:
"a wait with nobody reading is decorative". `happenstance-cloudflare`'s README calls it the adapter
with the thinnest evidence of the four. Its deployed runs so far last minutes, each on objects
created for that run, and none has grown one object, redeployed over it, or left it idle for hours.

## Options

- A. Skip the run, and say in the README that the store has not had one. Free, and `1.0.0` comes
  sooner. It lost because the store is the one a real application is being designed on.
- B. Run it on `main` before the candidate. It lost because the evidence would be about a build
  nobody can install, and it would hold the tag.
- **C. Run it once, on the published candidate (chosen).** It costs at least a week between the
  candidate and `1.0.0`.

## Decision

C. §8's list gains a sixth condition, which binds `1.0.0` and not the candidate:

- one deployed object, seven days, at most 300,000 events, with mixed appends, guarded appends and
  reads, redeploys and idle periods;
- no acknowledged event is lost, duplicated or reordered;
- the run stops for good at 10 million rows written;
- the results are committed with their date, commit and conditions, and the object is deleted.

The other five conditions stand, and so does the rule that an API change is `rc.N+1`. A later
candidate does not repeat this run unless it changes `happenstance-cloudflare`'s SQL or its schema.

The owner reviews the run's code in a pull request before anything is deployed.

## What would flip it

The run being unable to finish inside its row ceiling, or the account's spending limits stopping it.
Then the owner chooses between a shorter run and option A.

## Door

Two-way until `1.0.0` is published. It changes the plan of record, not a promise to consumers.
