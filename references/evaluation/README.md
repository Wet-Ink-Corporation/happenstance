# The evaluation record

The fourteen dated review and research documents [`RUNBOOK.md`](../../RUNBOOK.md)
was derived from. They are kept as **evidence, not instructions**: each records what
was found, when, and against which commit, so a decision the runbook now states in
one line can be traced back to the measurement that forced it.

## Two kinds of document live here, and they have opposite lifecycles

Everything described below this section — the original fourteen — is **immutable
evidence**. It is dated, pinned to a commit, cited by `file:line` from the runbook,
and must be superseded rather than edited.

Four documents added in August 2026 are the opposite. They are **mutable
speculation**, they are pinned to nothing, nothing cites them, and they have already
been revised several times in place. They explore an *application framework* built
above this library — not the library's contract — and they exist to be argued with
and rewritten. Read in order.

| Document | Explores |
|---|---|
| [`research-crux-integration.md`](research-crux-integration.md) | How happenstance and a [Crux](https://github.com/redbadger/crux) core meet: where the store sits, what an `AppendCondition` means across a peer set, what convergence asks of a projection |
| [`research-crux-composition.md`](research-crux-composition.md) | How an application composes without collapsing: vertical slices, the log as the mediator between them, what five other Elm-shaped ecosystems already paid for |
| [`research-crux-stack.md`](research-crux-stack.md) | What the thing is made of, whether Crux should be under it, and the supporting toolchain |
| [`research-crux-layer4-shape.md`](research-crux-layer4-shape.md) | What the framework would feel like to build against, worked against one small application |

Three rules for this second set, and the first one is the load-bearing one:

1. **Nothing in them is an ADR, and nothing in them should become one yet.** No
   decision has been taken. Where they carry a recommendation, it is a recommendation
   with revisit triggers attached, not a settled position.
2. They may be edited freely, unlike the fourteen. Each carries its own revision
   record where an earlier draft was wrong in a way worth remembering — see
   `research-crux-integration.md` §1, which records two corrections and why each
   error was the kind a reader would otherwise repeat.
3. They constrain nothing in `happenstance-core`. Where they identify a gap in the
   contract, the gap is stated as a question for the specification to answer, not as
   a requirement the framework imposes.

## Later additions, which are neither

[`review-baseline-audit-2026-12-20.md`](review-baseline-audit-2026-12-20.md)
(2026-12-20, pinned to `331fef0`) is the pre-sign-off audit of the `0.9.0` baseline,
and carries the first lifecycle — dated, pinned, immutable, superseded rather than
edited. Its §3 records two `happenstance-postgres` defects reproduced against a live
PostgreSQL 17: the `xid8` frontier does not hold ES-10 once the sequence is warm, and a
`SERIALIZABLE` conditional append does not see a concurrent `READ COMMITTED` append.

[`review-citation-drift.md`](review-citation-drift.md) (2026-08-10, pinned to
`3712c9b`) belongs to the first lifecycle — dated, pinned, immutable, supersede
rather than edit — but it is **not one of the fourteen**, and the runbook was not
derived from it and does not cite it. It is a byproduct: defects surfaced while
building [`standards/rust/`](../../standards/rust/README.md), each re-verified directly afterwards,
recorded because the alternative was losing them. It needs no rename
substitution; it was written after `7d6c1b0` and uses today's crate names.

Its §1 is the one worth knowing about from here, because it is about this
directory's own failure mode: six `file:line` citations in `SPECIFICATION.md` and
`.kb/decisions/0009` resolve, pass `spec-trace`, and point at the wrong line.
[`RUNBOOK.md:1713-1716`](../../RUNBOOK.md) predicted exactly that gap; the document
records that it has already recurred since phase 2 closed it, and names the
forty-line check that now catches the same class in `standards/rust/`.

[`ps-clause-pairing-sweep.md`](ps-clause-pairing-sweep.md) (2026-08-13, pinned to
`2136dde`) is the second of these, and carries the same lifecycle — dated,
pinned, **immutable, superseded rather than edited**. It is a byproduct of phase 6
rather than one of the fourteen: a census of every clause PS-1 – PS-37 in
[`spec/SPECIFICATION.md`](../../spec/SPECIFICATION.md) §4, asking of each whether
an implementation exists that satisfies the clause's `MUST` verbatim and fails a
conformance rule the tables assign to it — the question
[`xtask/src/spec_trace.rs`](../../xtask/src/spec_trace.rs) states in its own
header that it cannot answer. It **decides nothing**: seven clauses come out of it
carrying a defect and none is repaired there, because the pass that discovers and
the pass that decides were deliberately kept apart
([`repairing-a-frozen-clause-without-amending-it.md`](../../.kb/playbooks/repairing-a-frozen-clause-without-amending-it.md)).

Its verdict is **isolated** — the hypothesis that §4.11's rule table was populated
from a systematic assumption is not supported — and its headline is that one
supporting sentence of `.kb/open-questions/ps-1-states-no-progress-obligation.md`
does not survive re-derivation. The knowledge-base side of that is now **written**:
the `2026-08-13-projection-adrs` ingest wave consumed
`.kb/_intake/2026-08-13-ps-clause-pairing-sweep.md` and amended both
[`ps-1-states-no-progress-obligation.md`](../../.kb/open-questions/ps-1-states-no-progress-obligation.md)
and [`ps-19-scope-narrower-than-its-rule.md`](../../.kb/open-questions/ps-19-scope-narrower-than-its-rule.md),
each keeping its prior body byte-for-byte and gaining one dated section. Both
questions stay `status: accepted` with their owners unchanged: the sweep answered
the *"check the other 35 for the same shape"* sub-question of each and settled
neither question.

One correction has been made to the document since, and it is the exception the
immutable lifecycle above allows only because it is written down: an **erratum**
at the foot of the document, dated 2026-08-13, correcting the Src column for the
five integration-level rules (PS-26 – PS-30) and for PS-20. It changes no verdict,
no tally and no strength; it exists because a reader re-deriving the verdict from
that column alone would have reached `systematic` where the prose derives
`isolated`.

[`projection-batch-shape-evidence.md`](projection-batch-shape-evidence.md)
(2026-08-14, pinned to `cfd9231`) is the third, and carries the same lifecycle —
dated, pinned, **immutable, superseded rather than edited**. It is a byproduct of
phase 6 rather than one of the fourteen, and the runbook was not derived from it:
it answers one question, *did the two batch shapes disagree, and where?*, off a
single `cargo xtask ci` run in which two conformance harnesses drove the same
sixteen projection rules against `MemoryProjectionStore` and against a buffering,
replay-at-commit store written for the comparison. It carries a disagreement
vocabulary fixed **before** the ledger was filled, and a per-rule ledger covering
the whole of `for_each_projection_store_rule!` rather than the rules the author
remembered.

It **decides nothing**, and that is load-bearing rather than modest: the PS-3
exposure call belongs to `publication-and-positioning` and the freeze verdict to
`ladybug-projection-store`, so a document here that recommended either would be
this project authoring another's decision. Its two substantive results are that
fourteen rules agreed and two differ only in which fixture declines a capability,
and that the axis the pair spans is **narrower** than PS-2's — because
`MemoryProjectionStore` is itself already a deferred write set, which §4.11's
assignment of the CF-5 variant had assumed otherwise. It is cited from PS-3's
clause body in [`spec/SPECIFICATION.md`](../../spec/SPECIFICATION.md), so
`cargo xtask spec-trace` resolves it on every gate run.

[`phase-6-projection-proof.md`](phase-6-projection-proof.md) (2026-08-15, pinned to
`7620481`) is the fourth, and carries the same lifecycle — dated, pinned,
**immutable, superseded rather than edited**. A later run is a later document that
names this one; a correction never lands in place. It is phase 6's **proof
artefact**: the record of one `cargo xtask ci`, run whole rather than `--fast`, on
a working tree with no uncommitted changes, after both of the phase's last two
changes had landed.

It records **nouns**, because the sentence it exists to refuse is
`cargo xtask ci`: green. That sentence is true and is consistent with a
`CheckpointOnlyStore` quietly dropped from the registry, a second batch shape that
is the oracle wearing a hat, and a `wasm32` harness running two rules out of
sixteen. So the document names the conformance rule the deliberately wrong store
fails (`commit_is_atomic_with_the_read_model`) **and** the meta-test that asserts
it fails exactly there — two names, and it says which is which — both fixtures
that pass and how each was observed, every `OPTIONAL` gate step as ran or skipped
(four of four **ran**), and what the run does not cover: the MSRV, `wasm32`
*execution*, and PS-2's bar, which two testkit-side instruments do not clear.

It **decides nothing**, on the same reasoning as the two documents above: no
freeze verdict, no `unstable-projection` exposure verdict, no restatement of the
PS-3 finding, and no ratio over the mutant set in any form (ADR-0010).

**It is superseded, and it is kept.**
[`phase-6-projection-proof-at-closeout.md`](phase-6-projection-proof-at-closeout.md)
(2026-08-15, pinned to `04b1f4d`) is the fifth of these documents and the later
run this one's own header asked for. The superseded document is not wrong about
its subject — at `7620481` the enumeration held sixteen rules and §7.2 daggered
the seventeenth, and it says so — but it stopped describing the tree at
`dc363f4`, when `fresh_projection_has_no_checkpoint` landed against PS-38 and
the daggers came off. Under the lifecycle above, the repair for that is a later
dated document naming the earlier one, and never an edit; a project closing with
its proof artefact pointing at a superseded tree is a phase whose exit condition
is discharged by a description of something else.

The later document carries the same shape and the same refusals: the seventeen
rules in one enumeration, the two batch shapes and the outside-author fixture,
five harnesses across three emitters, every `OPTIONAL` gate step as ran or
skipped (four of four **ran**), and the same three limits — the MSRV, `wasm32`
*execution*, and PS-2's bar, which no instrument this workspace wrote can clear.
It adds one row the earlier ledger could not have: the gate step that holds a
shipped document's rule count to the enumeration, which exists because the
sentence the earlier document was superseded *by* had also gone stale in four
other places at once.

Three of the later document's claims are machine-held rather than reviewed —
`xtask/src/proof.rs`'s own `#[cfg(test)]` module reads **it**, and fails if
either test name, either fixture name or the limits section's two CI jobs are
absent. That constant is repointed at each supersession on purpose: a guard left
reading a superseded artefact still passes, and holds nothing anybody is going to
read.

[`phase-7-contract-defects.md`](phase-7-contract-defects.md) (2026-08-16, pinned to
`78a2170`) is the sixth, and carries the same lifecycle — dated, pinned,
**immutable, superseded rather than edited**. It is the record initiative **BR-01**
exists to produce: every defect that using the frozen `EventStore` / `Query` /
`ProjectionStore` contract revealed while the typed layer was built on it, phase 7
being the first time anything in this repository consumed that contract in anger.

Five entries, each carrying the same six labelled fields — id, the clause ID **with
its maturity marker**, what was attempted with the call site, what the contract did
instead, why it is a defect rather than a misuse, and the routing. **Not one is
fixed**, and the diff is what proves it: the commit that added this document touches
no path under `crates/**` or `spec/**`, which is AC-A02 expressed in git rather than
in prose. Two further findings are recorded as explicitly **not** entries — one the
contract already answers (ES-6 and ADR-0009), one with no clause ID at all, which is
classified `support` at the moment of finding rather than promoted by inventing a
citation. It closes with a reconciliation table giving every M2–M6 story that
declared a routing an explicit disposition, because a story's silence is
indistinguishable from a finding that was dropped.

[`phase-7-macros-verdict.md`](phase-7-macros-verdict.md) (2026-08-16, pinned to
`78a2170`) is the seventh, same lifecycle, and it answers one question:
`RUNBOOK.md:525`'s *is `happenstance-macros` in scope for 0.1?* It is a
**measurement**, not an opinion — the counting method is stated, the classification
is published line range by line range over
[`examples/course-subscriptions/src/main.rs`](../../examples/course-subscriptions/src/main.rs)
at the pinned commit, and the totals are derived by summing the rows rather than
asserted beside them, so a reader who disagrees with one range can recompute without
redoing the work. The ranges partition the file exactly: 532 of 532 lines.

Its verdict is **out**, at both extremes of its one contested block, and it
**contradicts** [`_design.md`](../../.bklg/from-contract-to-published-library/typed-layer-and-alpha-release/_design.md)'s
recorded 2.4 : 1 prediction by a factor of about five — which is the outcome that
prediction was written down as falsifiable to make possible. It reports both
altitudes side by side, because the doctest's 2.4 : 1 is a real fact about a
reader's first program and simply not the question AC-013 asked.

[`review-pre-publication-2026-09-03.md`](review-pre-publication-2026-09-03.md)
(2026-09-03, pinned to `56ef6c5`) is the eighth of these, and carries the same
lifecycle — dated, pinned, **immutable, superseded rather than edited**. It is
not one of the fourteen, and `RUNBOOK.md` was not derived from it.

It is the first review taken against the tree that will actually be published.
The fourteen were written at `9fd2337` and `2a65d76`; **652 commits and 77,354
insertions have landed under `crates/` since**, so most of what `0.2.0` ships
did not exist when it was last reviewed — `happenstance-testkit` gained 32,594
lines, `happenstance-core` 10,709, `happenstance` 10,556 and
`happenstance-sqlite` 8,143.

It **decides nothing**, on the same reasoning as the five documents above: the
commit that adds it touches no path under `crates/**` or `spec/**`, it writes no
ADR, amends no clause and changes no frontmatter. Where an entry implies a
decision it names the decision and its owner and stops. Ninety-two entries carry
the same seven labelled fields, each with the clause ID **and its maturity
marker** where one governs and an explicit statement where none does — and the
absence of a governing clause is itself one of its results, because the typed
layer sits outside the clause space by design (`spec/SPECIFICATION.md:102-107`)
and is now the crate most people will `cargo add`.

Two things distinguish it from the fourteen. It ships **six experiments**
(`experiments/gate-vacuity/`, `suite-against-wrong-adapters/`,
`event-clone-allocations/`, `shipped-append-condition-sql/`,
`one-connection-latency/`, `busy-timeout-margin/`), of which **three refuted or
qualified the finding that commissioned them** — including one remedy the review
itself had proposed. And it carries a *Corrections* section recording eight
errors the review made about its own output, three of them found by its own
completeness critic. Both are there for the reason this directory's first
section gives: a document that has been corrected and does not say so teaches
the next reader to trust it more than it has earned.

Its own headline is a fact about timing rather than about quality.
`happenstance`, `happenstance-core` and `happenstance-testkit` are already on
crates.io at `0.2.0-alpha.1`, which is a pre-release no `^0.2` requirement
resolves to — so a breaking change to any of the three is nearly free until
`0.2.0` and permanent after it. The document is ordered by when a fix stops
being available, not by severity.

[`status-audit-2026-10-06.md`](status-audit-2026-10-06.md) (2026-10-06, pinned to
`1f92d08`) is the ninth of these, and carries the same lifecycle — dated, pinned,
**immutable, superseded rather than edited**. It is not one of the fourteen, and
nothing in the runbook is derived from it or cites it.

It is a status-quo audit: the whole tree read against the vision, the roadmap, the
phase files and ADR-0066's definition of 1.0, to say how far the project has got
and what realistically remains. It **decides nothing**. It writes no ADR, moves no
clause and ticks no exit box; its recommendations are the owner's to take or leave.
It ran `cargo xtask ci` itself in an isolated worktree (green: 2,965 passed, 0
failed), and sent every material finding to two independent verifiers. Where they
judged a finding only partly true, the report uses their corrected wording and
says so.

It comes in three parts. The report is the record. The executive summary
[`status-audit-2026-10-06.html`](status-audit-2026-10-06.html) is a self-contained,
script-free page using system fonts, written for the owner rather than for a contributor. And
[`status-audit-2026-10-06/`](status-audit-2026-10-06/README.md) holds the evidence
the report cites: nine reader maps, eight dimension assessments, the verifier votes
and the effort model.

[`phase-20-confirmation-2026-10-11.md`](phase-20-confirmation-2026-10-11.md)
(2026-10-11, pinned to `c7b60e6`) has the same lifecycle. It is the confirmation
record #150 asked for: every acceptance criterion of HS-P0020, HS-P0021 and
HS-P0022, 214 in all, checked against the tree, and the narrative checks watched
failing on deliberately broken pages. It decides nothing; the gaps it found are
filed as #232 – #236.

[`livestore-prior-art-2026-10-11.md`](livestore-prior-art-2026-10-11.md)
(2026-10-11, pinned to `6da1032`) has the same lifecycle. It audits LiveStore, a
shipped TypeScript local-first library at the other end of the axis §5 of the
specification decides, against DCB and the sync clauses: thirty findings, each
adopted, adapted, rejected or already aligned. It decides nothing. ADR-0026 and
ADR-0027 carry the reasoning it informed and list it in their `source_paths`, and
the six issues it proposed are #242 – #247. It was converted from the audit's HTML
report when #247 filed it; only the markup changed.

## Every crate name in here is one rename out of date

All fourteen were written against commits `9fd2337` and `2a65d76`, before `7d6c1b0`
executed the rename [ADR-0006](../../.kb/decisions/0006-bare-name-to-the-typed-layer.md) decided.
Read them with the substitution applied: **`happenstance`** means the contract crate,
now `happenstance-core`, and **`happenstance-runtime`** means the typed layer, now
`happenstance`. Six of them — `ARCHITECTURAL-EVALUATION.md`, `PRESSURE-TEST.md`,
`revised-runway.md`, `review-packaging-semver.md`, `review-docs-adr.md` and
`review-dx-ergonomics.md` — also say `happenstance-core`, because each was written
while the rename was still being argued, so both names appear in them and mean one
crate at two different moments. `happenstance-macros` and `happenstance-cloudflare`
were only ever proposals and exist nowhere.

The substitution has one place it must **not** be applied mechanically: a migration
table. `review-packaging-semver.md` enumerates the rename file by file, in rows of
the form `happenstance` → `happenstance-core`, and rewriting the left-hand column
collapses the row into a tautology and destroys the only thing it recorded.

## Why the bodies are not corrected

A rewritten review is no longer the review that was performed. These documents are
dated and pinned to a commit; editing their vocabulary to match today's would make
them agree with a world they were written to criticise, and destroy the evidence
that the criticism came first. The runbook also cites `PRESSURE-TEST.md` by
`file:line` about twenty times, and those citations are load-bearing. This is the
rule ADR-0006 applied to ADR-0005's body and ADR-0007 applied to ADR-0006's:
supersede, never edit. The one permitted exception is repointing a `file:line`
citation at the file it already named — commit `3d43804` did this three times —
because it changes no claim, only whether a reader can follow one.

## None of this is current truth

[`spec/SPECIFICATION.md`](../../spec/SPECIFICATION.md) says what is
true now, clause by clause; [`RUNBOOK.md`](../../RUNBOOK.md) says what happens next
and who settles it. Where either disagrees with a document here, the document here is
the older observation and loses.

The three exploration documents lose to both for a different reason: they are not
observations at all. They describe something that does not exist, built on a
dependency that has not been accepted, to serve an architecture that has not been
spiked. Their value is the questions they sharpen and the mistakes they have already
made in private — not the answers they reach.
