# Handover

**Rewritten whole at the end of every session, never appended to.** History goes
in [`log.md`](log.md) and in each phase's session log; this file is only *now*. If
its `As of` line does not name `HEAD` or its parent, it is stale — trust
`git log` and the status table over it, and say so in the next session log.

The template is the headings below, in this order. Keep each section short enough
to read in one screen; link out for anything longer.

---

## As of

`claude/project-thread-joyihg`, cut from `origin/main` at `79afa82`. 2026-12-30.

**GitHub Issues is the tracker** ([ADR-0088](../.kb/decisions/0088-github-issues-is-the-tracker.md)).
Per-item progress is in the issues. This file, the status table and the phase files
are the plan of record. Unattended sessions follow [`afk.md`](afk.md).

## Where things are

**`0.8.0` is published** (all nine crates). **`0.9.0` is on `main` and not released**: the
manifests say `0.9.0`, the changelog section is still `[Unreleased]`, and there is no tag.
Phases 13–18 and 17b are done; phase 20 (#66) and phase 22 (#67) are in progress; phase 21
(`1.0.0`, #68) waits on 20. Phase 19 is off the 1.0 path.

**Hold `v0.9.0` until the defects below are fixed, or stated in its release notes.** The
[baseline audit](../references/evaluation/review-baseline-audit-2026-12-20.md) (#551) and a
second pass on 2026-12-30 found them, and the conformance suite passes despite them:

- Postgres, and Neon by reading its code: a read can miss an event that appears later at a
  lower position (#570), and an append condition does not see every concurrent writer (#571).
  ADR-0121 proposes one fix for both.
- SQLite with sync: a power cut can make a device reuse an event identity, and the hub then
  drops the new event (#572).
- Sync: a pull stalls silently when the next write group is over the peer's limits (#565).
- `MemoryEventStore` can reuse a position after a restore (#573).

The v1 unattended run of 2026-11-24 landed: ADR-0111, ADR-0112, ADR-0113, the rules for ES-6
and ES-31, SY-16's rule, and ES-29 / SY-6 as the `0.9.0` break (#546). Five `[FROZEN]` SY
clauses still name a rule nobody has written: SY-9, SY-13, SY-19, SY-26 and SY-35 (#535).
The rest of the audit is filed as #584 – #628, with milestones and blocked-by links.

## In flight

- The housekeeping PR this file arrives in. Nothing else is being built.
- **#550**, records ADR-0116 – ADR-0120: open for the owner, and it conflicts with `main`.
- **#549**, `SECURITY.md` for 1.x: finished, and waits for the release candidate on purpose.

## Next action

1. The defects that need no decision first: #565, #572 and #573, then #581 so a release cannot
   publish and then fail. All are `status:needs-triage`, so shape each before starting it.
2. #570 and #571, in five steps: measure what ADR-0121 costs (#584), the owner's ruling
   (#585), the two fixes (#586, #587) and the rules that hold them (#588).
3. The breaking changes that have to land before 1.0, if they are wanted: #574 – #578.
4. #387, which `testcontainers` 0.29 fixes by leaving
   `astral-tokio-tar`.
5. Phase 20's documentation, which starts at #155 and whose artefacts land in
   `references/evaluation/phase-20/`, never `.bklg/`.

```
repo:wet-ink-corporation/happenstance is:issue is:open label:status:ready-for-agent no:assignee -label:door:one-way
```

## Waiting on the owner

- **ADR-0121** (proposed, #585): the fix for #570 and #571. It adds a migration.
- **#535**: SY-9, SY-13, SY-26 and SY-35 cannot have a rule as their frozen text states them.
- **The outside reader (#166).** Phase 20 cannot close until a non-insider has read the
  docs, and the soak needs that reader again. The keyboard-only walks before it (#191, #194,
  #197) need a person too.
- **#550**: accept, amend or reject each of ADR-0116 – ADR-0120.
- Tagging and publishing `0.9.0`, after the defects.
- #188 and the `0.4.0` milestone look finished and are the owner's to close.
- #195: release tooling after 1.0. #527: its last two items each add a public item.
- #71: `happenstance-ladybug` 0.0.0 still 404s on crates.io.
- The deployed `workerd` leg runs only on a dispatch with `deployed_cloudflare` ticked (#515). Never tick it
  without asking.

## Do not re-open

Settled, with the record that settled it. Re-opening one needs a new decision
record, and the owner.

- Phase 17 is split at the release; 17b holds the additive half — ADR-0072.
- `happenstance-ladybug` is retired: excluded from the workspace, kept as a frozen
  record — ADR-0078, `wi-630032`.
- What 1.0 promises: nine crates, ladybug outside, versioning, `workerd` before
  1.0, soak, support window and licence — ADR-0066 and its seven `wi-*` atoms.
- The MSRV holds at 1.97.1, and after 1.0 a rise is bounded — ADR-0067.
- ES-10 stays global — ADR-0071.
- `happenstance-sync` is inside 1.0 — D-1, `wi-40b321`.
- Redkiln is retired until `redkiln-rs`; `.bklg/` is frozen and not advanced —
  D-2, `wi-016abe`, carried forward by ADR-0088.
- GitHub Issues is the tracker; exit criteria stay in the phase files — ADR-0088, D-5.
- Unattended sessions self-merge on green unless `door:one-way` — `wi-1fde8c`.
- Ingest is unconditional, with compensation — SY-1 – SY-7.
- Phase 13's nineteen clauses are frozen — ADR-0107, ADR-0105, ADR-0106.
- Phase 14's seven clauses are frozen, ES-39 as the refusal, and SY-32 with no real peer
  compacting yet — ADR-0108, ADR-0028.
- The projection port is frozen — ADR-0063.
- Phase 18's eight clauses are frozen, and the fan-out runner catches nothing —
  ADR-0102, ADR-0101.
- `happenstance-macros` is out of scope — ADR-0033.
- `[Unreleased]` ships in `0.4.0`; there is no `0.3.3` — `wi-052920`.
- An accepted decision's body is checked by `cargo xtask lint-kb` —
  `wi-38373d`.
- ADR-0111 – ADR-0115 are accepted, and their follow-ups are built.
- The store traits carry no method naming the store's identity — ADR-0109, which states
  what would reopen it.
- Phase 19 (SQLite on `wasm32`) is off the 1.0 path — phase 21's dependency row.

## Traps

- **Do not tag `v0.9.0` with the changelog as it is.** Its section is still headed
  `[Unreleased]`, so the release job would fail, before publishing anything (#581), and the
  tag could not be moved. Date the heading in the release PR.
- **A green suite does not clear Postgres or Neon.** The rules pass over both open defects
  (#570, #571); each fix lands with a rule that fails on today's code.
- **Four live-test files call a deprecated `rustls` function on purpose** (#582, the owner's
  choice): `ring` is the only provider the licence list admits. The exception is an
  `#[expect]`, so it fails the build if the deprecation is ever withdrawn.
- **The live Postgres tests run against a server you name.** Set `HAPPENSTANCE_POSTGRES_URL`,
  pass `--ignored --test-threads=1`, and give the server `max_connections` of 200 or more.
  With the variable unset they start a container.
- **Memory is tight on this machine.** Run cargo with `CARGO_BUILD_JOBS=2`. Background gate runs get stopped when the session idles, so run the temper gate in the foreground. Never stop a gate mid-run: `cargo hack --no-dev-deps` strips dev-dependencies, so restore with `git checkout -- '*Cargo.toml' Cargo.lock`.
- **`happenstance-cloudflare`'s wasm32 tests need Node 24.** The shim opens `node:sqlite` with `limits`, which Node 22 lacks, and refuses to open without it (ADR-0079).
- **Regenerate `harness/workerd/package-lock.json` with npm 11.** npm 10 crashes on the
  overrides; `npm ci` works with either.
- **The `workerd` harness runs whatever is in `harness/workerd/build/`.** Re-run
  `npm run build` (that is, `worker-build --release`) after any Rust change, or vitest
  tests the old wasm. `worker-build` is `cargo install worker-build --version 0.8.5`.
- **Spec and source edits shift `path:N` citations tree-wide.**
  - Snapshot the file first, then map old line numbers to new with difflib and repoint once.
  - Never repoint inside historical quotes: `SESSION-DECISIONS-*`, `RUNBOOK.md`, `references/`, `.kb/_governance`, experiment results, and released CHANGELOG sections.
  - An accepted atom's frontmatter `summary` must not change, even for a citation.
- **Rebasing over a lane that repointed the same citations:** take `main`'s version of each file whose diff is citation-only, recompute the shift from `main`'s copies, and apply it once. Hand-fix ranges whose endpoints fell in deleted text.
- **Git Bash mangles `rev:path`.** Set `MSYS_NO_PATHCONV=1` for `git show REV:path`.
- **A hook refuses shell edits whose command text mentions a `.rs` path,** even in markdown. Use the Edit tool.
- **Live Neon is a required check again** (#75, 2026-10-10, ADR-0087 D8). A Neon outage or an expired `NEON_*` secret now blocks merges; fix the endpoint or secret rather than dropping the check, which would need the owner.
- **Never touch `Fixture::arm_mid_batch_fault` or its *k*.** CF-39 is frozen
  (ADR-0066), and `Busy`, CF-23 and the `workerd` fixture all edit the testkit.
- **The gate's `tests` step is the memory hog.** Verify in slices with
  `cargo run -p xtask -- <step>`; do not pipe the whole gate into `tail`.
- **`cargo hack --no-dev-deps` rewrites manifests.** A killed gate run can strip
  dev-dependencies from every crate; check `git status` before believing a result.
- **SQLite's concurrency rule flakes on Windows**, worse with more CPU. Do not
  isolate the test to reproduce it; it is owned by two open questions already.
- **The redkiln plugin is disabled for this repository only**, in the gitignored
  `.claude/settings.local.json`. A fresh clone does not carry that file, so its
  hooks can still write to `.redkiln/telemetry/` — do not commit new telemetry.
- **The merge method varies**, and both squash and rebase rewrite commit ids. Cite
  the commit on `main` after the merge.
- **`cargo xtask lint-kb` needs history.** It compares `.kb/decisions/` against
  the merge base and fails on a shallow clone. Only a repointed `path:line`
  citation passes as a repair on an accepted body.
- **A staged file blocks `git rebase`.** The stray `.redkiln/telemetry/` change
  stays staged, so rebase a branch in a throwaway `git worktree` instead.
- **Thirteen of fourteen proposed freezes were refuted.** A clause's marker
  moves on evidence in the tree, not on an argument. ADR-0066 §2 records each.
