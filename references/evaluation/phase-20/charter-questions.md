# The documentation charter's open questions, settled

Issue [#181](https://github.com/Wet-Ink-Corporation/happenstance/issues/181), phase 20. The
charter of the documentation work carried eleven bullets it refused to settle in passing
(`.bklg/docs-that-teach/initiative.md:517-555`). This gives each one an answer, or says that
it is still open and where.

**Verdict.** Eight were answered by later work. One, the evaluator, is answered here. One is
still open and only the reader session can answer it. One was a note and not a question.

**The evaluator is a persona in their own right, and not an early stage of the application
author.** They have twenty minutes, and they finish by deciding whether to depend on the
library, before writing any code. So they want something else (is the claim true?), succeed
at something else (a sound yes or no), start on another page, and are tested another way
(which passages raised or lowered their trust). A person who decides no never becomes an
application author, and for them the documentation still did its job. Folding the two together
would hide that reader. Three things already in the repository assume it: this charter's own
scenarios 7 and 9, the site's audience table (`runbook/phases/22-docs-site.md:127-132`), and
the reader session's choice of whom to watch (`session-protocol.md`, DT-9).

The case against is that both share one fear, adopting on a claim that doesn't generalise. The
earlier publication work weighed that and, on 2026-08-12, planned a path for evaluators without
a persona (`.bklg/from-contract-to-published-library/closeout-and-durable-audience/persona-and-journey-intake-staging/spec.md:309`).
It was never written into `.kb/product/`. The site's table came seven weeks later and lists the
evaluator as one of four personas. This follows the later one.

No persona goes into `.kb/product/` from here. None has been watched, and that folder refuses
one that hasn't.

| Fact | Value |
| --- | --- |
| Tree | `1f1f1362716a5a9ad774b66e1448e0c40b7f1fb7`, `main` on 2027-01-01, the baseline in [`clause-completeness.md`](clause-completeness.md) |
| Observed by | Claude, in an unattended session. No person repeated it |

Charter lines are in `.bklg/docs-that-teach/initiative.md`.

| Question | Charter line | State | Where it was settled, and what was settled |
| --- | --- | --- | --- |
| Q1: what the chapters are, and how they are hosted | 517 | answered on the record | `xtask/src/site.rs`, `READING_ORDER`, holds the chapters in order. `runbook/phases/22-docs-site.md:22-29` settled the hosting: `docs/` is the text and a Zola site renders it. That replaced the earlier "no site" answer in `checked-documentation-surface/_design.md` |
| Q2: where a documentation discipline lives | 521 | answered on the record | `standards/pages/README.md`. A separate set of rules beside the Rust ones, pinned by path and checked by `cargo xtask lint-pages` |
| Q3: whether the runbook grows a phase for documentation | 526 | answered on the record | `runbook/phases/20-docs-that-teach.md` and `runbook/phases/22-docs-site.md`. It grew two |
| Q4: which documentation MUSTs exist, by clause id | 528 | answered on the record | `xtask/src/lint_narrative.rs`, `FROZEN_DOC_MUSTS`. One list the gate holds, compared with the specification in [`clause-completeness.md`](clause-completeness.md) |
| Q5: how this work and the other persona work reconcile | 531 | answered on the record | `.bklg/docs-that-teach/_decomposition.md:116-123` chose to run in parallel and reconcile at the end. `runbook/phases/22-docs-site.md:112-132` did the reconciling: two sets became four personas, as a draft |
| Q6: which of the ten opportunities came first | 534 | answered on the record | `.bklg/docs-that-teach/_decomposition.md:18-25` assigns the work to six projects. The diagram gap, which the question names, was deferred: `application-author-path/_design.md:174-204` ships none |
| Q7: whether the adapter path waits for the application author's | 536 | answered on the record | `.bklg/docs-that-teach/_decomposition.md:278-280`. Same pass, later in the order |
| Q8: whether the evaluator is a persona | 538 | answered on the record | The statement above the table. This is the one answer that this record makes and doesn't find |
| Q9: whether this project's vocabulary answers the field's missing noun | 541 | open_question atom | [`no-replacement-noun-for-the-aggregate.md`](../../../.kb/open-questions/no-replacement-noun-for-the-aggregate.md). The charter says only a reader session can settle it, and none has run |
| Q10: three claims to check again on the merged tree | 544 | answered on the record | Checked at `1f1f1362`. `examples/outside-projection-adapter/`: present. `references/seeds/measured-not-claimed.md`: present. `publication-and-positioning/_design.md`: present, under `.bklg/from-contract-to-published-library/`, dated 2026-08-12. HS-S0131 moved from planned to `implement` before `.bklg/` was frozen, and its personas never reached `.kb/product/` |
| Q11: whether any discovery document is missing | 553 | not a question | The charter answers itself: none is |

## Where this departs from the plan

- The story asked for a section added to the charter that marks each question answered.
  `.bklg/` has been frozen since, so the charter is unchanged and this record is the only one.
- It asked for the open question to be staged for a tool that is retired. The atom is written
  by hand and listed in `.kb/maps/open-questions-index.md`, which is today's way.
