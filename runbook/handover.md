# Handover

**Rewritten whole at the end of every session, never appended to.** History goes
in [`log.md`](log.md) and in each phase's session log; this file is only *now*. If
its `As of` line does not name `HEAD` or its parent, it is stale — trust
`git log` and the status table over it, and say so in the next session log.

The template is the headings below, in this order. Keep each section short enough
to read in one screen; link out for anything longer.

---

## As of

`claude/593-release-0-9-0`, the `0.9.0` release pull request. 2026-12-31.

**GitHub Issues is the tracker** ([ADR-0088](../.kb/decisions/0088-github-issues-is-the-tracker.md)).
Per-item progress is in the issues. This file, the status table and the phase files
are the plan of record. Unattended sessions follow [`afk.md`](afk.md).

## Where things are

**This is the `0.9.0` release pull request.** Until the owner tags its merge commit, `0.8.0` is
the published version; `git tag` and crates.io say which is true now. Phases 13–18 and 17b are
done; phase 20 (#66) and phase 22 (#67) are in progress; phase 21 (`1.0.0`, #68) waits on both.
Phase 19 is off the 1.0 path.

The defects that held the tag are fixed on `main`: #560, #565, #570, #571, #572 and #573. The
[baseline audit](../references/evaluation/review-baseline-audit-2026-12-20.md) (#551) found them.
The rest of the audit is filed as #584 – #628, with milestones and blocked-by links.

## In flight

- **#650, #653 and #655**: breaking changes for 1.0, reviewed, and held until `v0.9.0` is tagged.
  After it, the workspace version moves first, to `0.10.0` or `1.0.0-rc.1`. The semver job
  enforces that for #650 and #653. It cannot see #655, whose break is a behaviour.
- **#657**: ADR-0127, a record that waits for the owner.
- **#549**, `SECURITY.md` for 1.x: finished, and waits for the release candidate on purpose.

## Next action

The order the owner agreed on 2026-12-30 (#593), with its finished steps removed:

1. The owner tags `v0.9.0` on this pull request's merge commit and approves the publish job
   ("Cutting a release" in [`CONTRIBUTING.md`](../CONTRIBUTING.md)). Then close #593.
2. Move the workspace version, then land the breaking changes held for 1.0 (above).
3. The clauses that wait for a shipped `0.9.0`: PS-40 and PS-41 (#628).
4. What a Durable Object application needs: #453, #557, then the soak (#559).
5. The rest. Phase 20's documentation starts at #155, and its artefacts land in
   `references/evaluation/phase-20/`, never `.bklg/`.

```
repo:wet-ink-corporation/happenstance is:issue is:open label:status:ready-for-agent no:assignee -label:door:one-way
```

## Waiting on the owner

- **The outside reader (#166).** Phase 20 cannot close until a non-insider has read the
  docs, and the soak needs that reader again. The keyboard-only walks before it (#191, #194,
  #197) need a person too.
- Tagging and publishing `0.9.0` (#593), and rulings on ADR-0125, ADR-0126 and ADR-0127.
- The PS-40 and PS-41 freeze, once `0.9.0` has shipped (#628).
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

- **Four live-test files call a deprecated `rustls` function on purpose** (#582, the owner's
  choice): `ring` is the only provider the licence list admits. The exception is an
  `#[expect]`, so it fails the build if the deprecation is ever withdrawn.
- **The live Postgres tests run against a server you name.** Set `HAPPENSTANCE_POSTGRES_URL`,
  pass `--ignored --test-threads=1`, and give the server `max_connections` of 200 or more.
  With the variable unset they start a container.
- **Memory is tight on this machine.** Run cargo with `CARGO_BUILD_JOBS=2`. Background gate runs get stopped when the session idles, so run the temper gate in the foreground.
- **`happenstance-cloudflare`'s wasm32 tests need Node 24.** The shim opens `node:sqlite` with `limits`, which Node 22 lacks, and refuses to open without it (ADR-0079).
- **Regenerate `harness/workerd/package-lock.json` with npm 11.** npm 10 crashes on the
  overrides; `npm ci` works with either.
- **The `workerd` harness runs whatever is in `harness/workerd/build/`.** Re-run
  `npm run build` (that is, `worker-build --release`) after any Rust change, or vitest
  tests the old wasm. `worker-build` is `cargo install worker-build --version 0.10.0`.
- **Spec and source edits shift `path:N` citations tree-wide.**
  - Run `cargo xtask repoint`. It moves them, lists the ones it could not, and is safe to run again.
  - It never repoints inside historical quotes, and neither should you: `SESSION-DECISIONS-*`, `RUNBOOK.md`, `references/`, `.kb/_governance`, experiment results, and released CHANGELOG sections.
  - An accepted atom's frontmatter `summary` must not change, even for a citation.
- **Rebasing over a lane that repointed the same citations:** take either side of a conflict that is only citation numbers, then run `cargo xtask repoint --again`. Read what it moved: `--again` also overwrites a number you corrected by hand.
- **Git Bash mangles `rev:path`.** Set `MSYS_NO_PATHCONV=1` for `git show REV:path`.
- **A hook refuses shell edits whose command text mentions a `.rs` path,** even in markdown. Use the Edit tool.
- **Live Neon is a required check again** (#75, 2026-10-10, ADR-0087 D8). A Neon outage or an expired `NEON_*` secret now blocks merges; fix the endpoint or secret rather than dropping the check, which would need the owner.
- **Never touch `Fixture::arm_mid_batch_fault` or its *k*.** CF-39 is frozen
  (ADR-0066), and `Busy`, CF-23 and the `workerd` fixture all edit the testkit.
- **The gate's `tests` step is the memory hog.** Verify in slices with
  `cargo run -p xtask -- <step>`; do not pipe the whole gate into `tail`.
- **`cargo hack --no-dev-deps` rewrites manifests.** The gate runs it in a copy under
  `target/` (#620), so stopping the gate leaves your tree alone. Run by hand, it does not:
  use `cargo xtask in-copy hack ...`.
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
