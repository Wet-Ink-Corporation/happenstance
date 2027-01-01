# Phase 21 — `1.0.0`

**Goal.** The crates phase 16 named, published at `1.0.0`, making exactly the
promises phase 16 wrote down. ADR-0066 names nine: `happenstance-core`,
`happenstance`, `happenstance-testkit`, `happenstance-sqlite`,
`happenstance-cloudflare`, `happenstance-postgres`, `happenstance-neon`,
`happenstance-sync` and `happenstance-sync-testkit`. `happenstance-ladybug` is
outside 1.0, and since phase 17 retired (ADR-0078), so it has no `0.x` line to keep.

**Why here.** Last, by definition. Its dependency row is 13, 14, 16, 17, 17b, 18,
20 and 22. Sync is inside 1.0 by D-1, so replication and retention are proved before the
promise is made. The documentation site is inside by ADR-0120: the outside reader starts there.

**Decisions it settles.** None. A decision taken here is one phase 16 missed, and
the right response is to go back and record it there.

**Work**

- [ ] #192 · **The clause audit, mechanically.** Every clause on a promised surface is
      `[FROZEN]`, or carries the disposition phase 16 gave it. That audit is now a
      lint, not a reading: `runbook_clause_ledgers_match_the_specification` in
      `xtask/src/lints.rs`, held since phase 16 over *The 1.0 dispositions* in
      [`ledgers.md`](../ledgers.md), so the dispositions and the specification
      cannot drift apart without the gate saying so. Its grammar already refuses
      a `renew-past-1.0` cell with no falsifier — a renewal without one is a
      deferral by another name, the shape CF-38 refuses in a marker. What is left
      for this phase is to watch it pass with no `freeze-by-*` row remaining:
      every one gone to `[FROZEN]`, or re-dispositioned by a record. Confirm, by
      reading the rows rather than the lint, that each surviving
      `renew-past-1.0` falsifier names an instrument and not just a worry.
- [ ] #195 · **Versioning after `1.0.0`** (ADR-0066). The nine crates ship `1.0.0` in
      lockstep and version independently from then on. Choose and configure the
      release tooling that makes that cheap — `release-plz` or `cargo-release` —
      and record the choice here. Each adapter declares the core it needs as
      `happenstance-core = "1.N"`, held honest by phase 17's minimal-versions job,
      and each adapter README states its conformance as *"passes
      `happenstance-testkit` X.Y"*.
- [x] #198 · **The semver baseline.** `cargo-semver-checks` against `0.4.x` reports no
      break that is not traced to a decision — phase 17's, ADR-0070's `Chunk`, or
      phase 18's removal of `happenstance`'s `unstable-projection` (recorded in
      its session log).
- [x] #199 · **The promise meets `PUBLISHABLE`** (ADR-0066 §1). Promised and publishable
      are different facts, reconciled here: `xtask/src/package.rs`'s
      `PUBLISHABLE` and the semver job's package list both name
      `happenstance-sync` and `happenstance-sync-testkit`, and `reconcile` passes
      with nine. **Met by #108 part E**, which made both crates publishable.
- [ ] #201 · **The MSRV statement** in each crate's documentation matches ADR-0067: the
      floor is 1.97.1; after 1.0 it rises only in a minor, only to a stable
      release at least six months old when that minor ships, and always with a
      `CHANGELOG.md` entry. The statement says what the promise rests on —
      resolver 3's MSRV-aware fallback — in one sentence a consumer can check.
- [ ] #203 · **A reader from outside** runs the documentation's opening path against the
      release candidate, and what they stumble on is dispositioned — the method
      `HS-P0024` establishes. This is the same session as `HS-P0024`'s (#167), run once
      on the candidate. So the candidate does not wait for phase 20, and `1.0.0` does
      (the owner, 2027-01-01). `HS-P0024`'s protocol does not start until `HS-P0023` (#155)
      is in the tree the reader walks. If that lands after `rc.1`, the session walks the
      first candidate that holds it.
- [ ] #559 · **A week on a deployed Durable Object**
      ([ADR-0133](../../.kb/decisions/0133-1-0-0-waits-for-a-week-on-a-deployed-object.md)):
      the published candidate on one object for seven days. The owner reviews the code
      before it is deployed.
- [ ] #205 · **`1.0.0-rc.1`, then a soak**, then `1.0.0`. ADR-0066 sets the soak: no
      time floor, and it ends when all of these hold on the release candidate —
      all nine crates render on docs.rs from the registry;
      `examples/outside-projection-adapter` and one other example build against
      the registry rc rather than the path; the registry semver baseline is
      clean; the outside-reader pass above has run against the rc; and no defect
      the rc surfaced needs an API change. Any API change is `rc.N+1`, and the
      conditions are checked again.
- [x] #207 · `SECURITY.md` rewritten for a stable line (ADR-0066): its scope lists the
      nine crates, not the seven it names today; its supported-versions table
      reads *the latest `1.x` minor, plus security fixes on the previous major for
      six months after the next major ships*; it states ADR-0066's licence
      promise, that the nine crates stay `MIT OR Apache-2.0` for all of 1.x; it
      carries ADR-0066 §5's semver exemption list, mirrored into `CHANGELOG.md`'s
      account of what semver covers; and its *"Pre-1.0"* section goes.
- [ ] #209 · **Confirm the dependency row still names 13 and 14.** D-1 put sync inside
      1.0, and the [status table](../README.md#status)'s row for this phase is
      what enforces it. Phase 16 confirmed it; re-read it here, because a row
      edited in passing is the failure this runbook was split to prevent.

**Proof artefact.** The crates live at `1.0.0` and rendering on docs.rs, and the
per-clause disposition table from phase 16 with every row checked.

**Exit criteria**

- [ ] Every crate phase 16 named — nine, by ADR-0066 — is published at `1.0.0`.
- [ ] The clause audit is clean, and no `renew-past-1.0` row lacks its falsifier.
- [ ] The soak's conditions all held on the last release candidate, and ADR-0133's run of a
      candidate finished clean.
- [ ] The semver baseline is clean.
- [ ] The status table has a `1.0.0` milestone row, and the lint holds it.
- [ ] The specification is reconciled against this phase's changes (session
      protocol step 6), and `cargo xtask spec-trace` passes.

**Estimate.** 3–5 days, plus the soak.

**Session log**

- **2026-11-25** (#209, first half). The status-table row was re-read against D-1: it
  names 13 and 14 (`runbook/README.md`, phase 21: 13, 14, 16, 17, 17b, 18, 20), so sync
  stays inside 1.0. The prose under *Why here* omitted 17b and now matches the row. Whether
  phase 22 gates `1.0.0` is the owner's, drafted as a `proposed` record; the row is not
  edited. No exit criterion is ticked.
- **2026-12-30** (#209, second half). The owner decided that phase 22 gates `1.0.0`
  ([ADR-0120](../../.kb/decisions/0120-phase-22-gates-1-0.md)). 22 joins the row and *Why
  here*. No exit criterion is ticked.
- **2027-01-01** (#203, #205). The owner decided that `1.0.0-rc.1` is tagged before the
  outside reader is found. One reader session, on the candidate, serves both phase 20's
  `HS-P0024` and ADR-0066's soak condition. The dependency row stands: it gates `1.0.0`.
  Phase 20's issues moved from the `1.0.0-rc.1` milestone to `1.0.0`. No exit criterion
  is ticked. The owner also decided that `1.0.0` waits for a week-long run of the candidate on
  one deployed Durable Object (#559, ADR-0133), beside ADR-0066's conditions. And the name
  `happenstance-ladybug` is free: ADR-0078 says the `0.0.0` reservation stands, but crates.io
  has no such crate, and the owner let the name go on 2026-12-30 (#71).
- **2027-01-01** (#198, #207, #195, #192; unattended). **Semver:** the nine crates against `0.9.0`, the
  latest release, fire no lint. Against `0.4.6` every finding is one of these: `Projection`'s `type Error`
  and `ProjectionError`'s third parameter (ADR-0074, the `0.5.0` trace's H3), and the `0.9.0` trace's
  T1, T2, H7 and H14. The behaviour changes since `0.9.0` are the changelog's `1.0.0-rc.1` trace.
  **Tooling:** `release-plz`, by ADR-0119, configured to propose versions and nothing else (#756).
  `release.yml`, the tag rules and a version in each manifest are left, and none holds the candidate.
  **Clause audit:** the twelve `renew-past-1.0` rows were read, and CF-14, CF-17 and CF-34 are
  put to the owner on #192. No exit criterion is ticked.
- **2027-01-01** (#628, #192). ADR-0135 freezes PS-40, PS-41, PS-42, CF-14, CF-17, CF-34, CF-46, SY-41
  and SY-42, proposed for the owner. The ledger has no `freeze-by-N` row left. The nine rows that
  stay open are renewed past 1.0, each against a falsifier that names what would show it. No exit
  criterion is ticked.
