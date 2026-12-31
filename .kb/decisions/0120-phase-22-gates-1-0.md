---
id: kb-decision-0120
title: 1.0.0 waits for phase 22, the documentation site
kind: decision
status: accepted
authority_tier: decision
adr_id: ADR-0120
reversibility: high
phase: 21
supersedes: null
superseded_by: null
summary: >-
  Accepted 2026-12-30 by the owner (#209, second half). Phase 21's dependency row was 13, 14, 16,
  17, 17b, 18, 20, and phase 22 (the site) was in neither the row nor the prose. The v1 AFK run
  proposed on 2026-11-25 that the site stay off the gate, and named what would flip that: the
  outside reader having to start at the site. Phase 22's own exit criteria say the site is where
  that reader starts, so the owner chose the opposite: phase 22 joins phase 21's row, and 1.0.0
  waits for its exit.
depends_on:
  - kb-decision-0066
related:
  - kb-decision-0088
source_paths:
  - runbook/README.md
  - runbook/phases/21-one-point-oh.md
  - runbook/phases/22-docs-site.md
last_reviewed: 2026-12-30
---

# `1.0.0` waits for phase 22, the documentation site

**Accepted 2026-12-30** by the owner (#209). First drafted on 2026-11-25 by the unattended v1 run,
which recommended the opposite; option A below is that recommendation.

## Context

D-1 put sync inside 1.0, and phase 21's status row enforces it: 13, 14, 16, 17, 17b, 18, 20
(`runbook/README.md`). Phase 22, the documentation site, was in neither that row nor phase 21's
prose. The site is live, deployed from `main` by `pages.yml`, and lacks only its exit evidence.

ADR-0066's soak conditions are that all nine crates render on docs.rs from the registry, that two
examples build against the registry rc, that the registry semver baseline is clean, that the
outside-reader pass has run against the rc, and that no defect the rc surfaced needs an API change.
None names the site. But phase 22's exit criteria tell the phase-20 friction log (HS-P0024) that
the site is where its reader now starts, so the reader 1.0 waits for meets the site first.

## Options

- A. Phase 22 does not gate 1.0. The site presents `docs/`, which the gate already compiles, and
  its exit closes whenever its evidence is in. It lost because the outside reader would start on
  an unfinished page.
- **B. Phase 22 gates 1.0 (chosen).** Little work is left, and the first readers of 1.0 get a
  finished guide. The cost is one more item that can hold the release.

## Decision

B. Phase 22 is in phase 21's row and prose, and epic #67 blocks epic #68.

## What would flip it

The outside reader no longer starting at the site, or the site's exit waiting on something that has
nothing to do with what a newcomer reads.

## Door

Two-way. It changes the plan of record, not anything published.
