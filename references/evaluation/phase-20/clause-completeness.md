# Every documentation MUST in the specification is classified

Issue [#180](https://github.com/Wet-Ink-Corporation/happenstance/issues/180), phase 20. This
is the record two stories planned: the baseline commit, and the comparison between the
documentation obligations `spec/SPECIFICATION.md` words and the list the gate holds.

**Verdict.** No clause words a documentation obligation that the list misses, and no entry in
the list is out of date about which clauses word one. Three entries were out of date about
something else: they said the contract's documentation lacked a sentence. Two of those
sentences already existed. This change wrote the third and pinned all three.

## The tree

| Fact | Value |
| --- | --- |
| Baseline commit | `1f1f1362716a5a9ad774b66e1448e0c40b7f1fb7`, `main` on 2027-01-01 |
| Checkout | this repository, branch `claude/180-clause-completeness`, before its first edit |
| Observed by | Claude, in an unattended session. No person repeated it |

The plan asked for the merge commit of `initiative/from-contract-to-published-library`. That
branch is no longer on GitHub. Its work reached `main` long ago, so the baseline is a commit
of `main`. This is the commit for #180's comparison only. The closing run of the phase
records its own.

## What the checker printed

```console
$ cargo xtask spec-trace
CF-25 portfolio: 7 axes; 3 frozen port(s) (EventStore, ProjectionStore, SyncPeer), 15 ledger row(s) discharged: 11 adapter at the far end, 4 accepted by a record, 0 carried by an open clause; 0 row(s) of ports with nothing frozen not walked. Not read: the near end, an axis a port sits on with no row, and what a record says beyond naming the axis and the port
223 clauses (198 FROZEN, 16 PROVISIONAL, 2 DEFERRED, 7 NON-NORMATIVE), 178 conformance rules, 62 e2e cases (0 claimed by no clause), 436 citations checked (86 anchored to their subject, 12 external)
89 rule name(s) a clause cites and the suites cannot resolve, each declared: 80 confirmed present in a file the suites do not read, 8 not rule names, 1 unwritten
traceability: no problems found; §7.1–§7.2 matches the checker

$ cargo xtask narrative
  28 pages, all consistent
```

`spec-trace` checks the specification against itself: ids, citations, and the rules its
clauses name. It does not judge whether a doc comment meets its obligation well. `narrative`
does the comparison below on every run of the gate, so an unclassified clause turns the gate
red.

## Where the list is

There is one list, `FROZEN_DOC_MUSTS` in `xtask/src/lint_narrative.rs`. To find it again:
`git grep -n 'const FROZEN_DOC_MUSTS'`. The phrases that make a clause a candidate are
`DOCUMENTATION_OBLIGATIONS` in the same file. The table below describes that list and does not
replace it.

## The two differences

- **Candidates the list does not classify: none.** The specification did not outgrow it.
- **Entries that are no longer candidates: none.** The list did not go stale against the
  specification.

Four clauses joined the list after it was first written on 2026-08-17 (`e313b4697`): VT-36,
CF-17, CF-43 and CF-44. Each was classified when it arrived, and each puts its obligation on
a store or a fixture.

One limit, which the module also states: a clause that words its obligation without any of the
listed phrases is invisible to this comparison.

## What was out of date

The gate reads the file behind a pinned entry. It never rereads the reason on an excluded one.

- **PS-31** was excluded because `projection.rs` did not say that a projection which emits
  events is out of scope. It says so in its module documentation. Pinned.
- **PS-36** was excluded because `projection.rs` did not say that the `Send` flavour needs
  `Batch: Send`. It says so in two places. Pinned.
- **ES-26** was excluded because nothing said that `after` being exclusive while `from` is
  inclusive is deliberate. Nothing did. `Guard::after` in `append.rs` now says it, and why.
  Pinned. The test that holds the list against the tree failed with the entry pinned and the
  sentence absent, and passed once it was written.

## Every entry

| Clause | Classified as | Since | Where, or why not |
| --- | --- | --- | --- |
| VT-13 | pinned | in the first enumeration | pinned to `crates/happenstance-core/src/event.rs` |
| VT-15 | pinned | in the first enumeration | pinned to `crates/happenstance-core/src/tag.rs` |
| VT-17 | pinned | in the first enumeration | pinned to `crates/happenstance-core/src/tag.rs` |
| VT-21 | excluded | in the first enumeration | not pinned: the obligation is on a store — `MUST document its actual limit` — not on the contract's own documentation |
| VT-22 | excluded | in the first enumeration | not pinned: as VT-21: the limit a store documents is the store's, not the contract's |
| VT-24 | excluded | in the first enumeration | not pinned: as VT-21: the limit a store documents is the store's, not the contract's |
| VT-36 | excluded | added since 2026-08-17 | not pinned: as VT-21: a store that declares a tags-per-batch ceiling documents its own number, not the contract's |
| VT-32 | pinned | in the first enumeration | pinned to `crates/happenstance-core/src/event.rs` |
| VT-33 | pinned | in the first enumeration | pinned to `crates/happenstance-core/src/tag.rs` |
| ES-19 | pinned | in the first enumeration | pinned to `crates/happenstance-core/src/store.rs` |
| ES-23 | pinned | in the first enumeration | pinned to `crates/happenstance-core/src/store.rs` |
| ES-23 | adapter-owned | in the first enumeration | five adapter test targets named `cancellation_statement.rs` |
| ES-24 | pinned | in the first enumeration | pinned to `crates/happenstance-core/src/store.rs` |
| ES-26 | pinned | in the first enumeration | pinned by this change to `crates/happenstance-core/src/append.rs` |
| ES-35 | excluded | in the first enumeration | not pinned: `[PROVISIONAL]`, and the obligation is on an adapter that declines durability rather than on the contract |
| ES-40 | excluded | in the first enumeration | not pinned: `[PROVISIONAL]`. Its discharge at `append.rs:29` is present today and would anchor on `# A claim about one store's log, not about the world`, so this becomes a pinned entry the day the clause freezes |
| PS-31 | pinned | in the first enumeration | pinned by this change to `crates/happenstance-core/src/projection.rs` |
| PS-34 | excluded | in the first enumeration | not pinned: `[PROVISIONAL — contingent on PS-5]`, and dead the moment `type Batch;` lands |
| PS-36 | pinned | in the first enumeration | pinned by this change to `crates/happenstance-core/src/projection.rs` |
| SY-32 | excluded | in the first enumeration | not pinned: `[DEFERRED]`, and `SyncPeer` is `happenstance-sync`'s port rather than the contract's |
| CF-17 | excluded | added since 2026-08-17 | not pinned: as CF-39, and the sentence is CF-39's verbatim — `The fixture MUST state the mechanism` — an obligation on a fixture over an adapter rather than on the contract's own documentation. It arrived when L1-2's remediation gave `REOPEN` the declaration obligation `MID_BATCH_FAULT` already had |
| CF-35 | excluded | in the first enumeration | not pinned: the obligation is on this specification's own clauses and is discharged by `cargo xtask spec-trace` (CF-38), not by a doc comment |
| CF-39 | excluded | in the first enumeration | not pinned: the obligation is on a fixture — `The fixture MUST state the mechanism` — not on the contract's own documentation |
| CF-40 | excluded | in the first enumeration | not pinned: as CF-39: the ceilings a fixture states are the fixture's |
| CF-43 | excluded | added since 2026-08-17 | not pinned: as CF-39, and the sentence is CF-39's verbatim — `The fixture MUST state the mechanism` — for `RESET_REFUSAL`: the mechanism a fixture states is its store's, not the contract's own documentation |
| CF-44 | excluded | added since 2026-08-17 | not pinned: as CF-39, and the sentence is CF-39's verbatim — `The fixture MUST state the mechanism` — for `READ_FAULT` (ADR-0111): the mechanism a fixture states is its store's, not the contract's own documentation |
