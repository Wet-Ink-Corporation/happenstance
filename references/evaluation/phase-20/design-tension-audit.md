# The ten design tensions, audited

Issue [#182](https://github.com/Wet-Ink-Corporation/happenstance/issues/182), phase 20. The
charter of the documentation work named ten choices that could go either way, DT-1 to DT-10,
and gave each to one project. This checks that each was made and written down.

**Verdict.** Nine are resolved in the design document of the project that owns them. DT-9 was a
gap in its project's design document and is resolved elsewhere, in the reader session's
protocol. None is open. Three later facts bear on a resolution without undoing it, and they
follow the table.

| Fact | Value |
| --- | --- |
| Tree | `1f1f1362716a5a9ad774b66e1448e0c40b7f1fb7`, `main` on 2027-01-01, the baseline in [`clause-completeness.md`](clause-completeness.md) |
| Observed by | Claude, in an unattended session. No person repeated it |
| Tensions | `.bklg/docs-that-teach/initiative.md:485-494` |
| Owners | `.bklg/docs-that-teach/_decomposition.md:150-159` |

Each line cited was opened, and the text there is the resolution the row states. "As shipped"
is a separate question, answered by reading the published pages and checks. Paths in the
evidence column are under `.bklg/docs-that-teach/`. Every row was observed by Claude at
`1f1f1362`.

| Tension | Owner | Evidence | Outcome | Resolution | As shipped |
| --- | --- | --- | --- | --- | --- |
| DT-1: which earlier mental model the teaching argues against | HS-P0022 `application-author-path` | `application-author-path/_design.md:81-120` | resolved | Start from the reader's rule, and name one-stream-per-entity once, under one heading | That heading is *Where your streams went* in `docs/carry-your-invariant.md`, and three pages link to it. See the first note below |
| DT-2: a named taxonomy, or only one need per page | HS-P0021 `page-need-discipline` | `page-need-discipline/_design.md:168-212` | resolved | A closed set of four needs: the known taxonomy without `reference`, plus `orientation` | `NEEDS` in `xtask/src/lint_pages.rs` holds four, and the gate checks every page against it |
| DT-3: where finding your way lives | HS-P0021 `page-need-discipline` | `page-need-discipline/_design.md:214-238` | resolved | A need of its own, `orientation`, which may only link | `docs/read-the-worked-example.md` declares it. `docs/README.md` is the index |
| DT-4: how the first page reveals complexity | HS-P0022 `application-author-path` | `application-author-path/_design.md:122-168` | resolved | Three steps, each a complete program | The three programs are in `docs/first-encounter.md` |
| DT-5: whether the shift gets a diagram | HS-P0022 `application-author-path` | `application-author-path/_design.md:170-204` | resolved | No diagram. Four named steps and a table | No page under `docs/` has an image. See the third note below |
| DT-6: whether the wrong model is real code | HS-P0022 `application-author-path` | `application-author-path/_design.md:206-262` | resolved | Real code that runs, differing from the right version in one expression | It runs under *What a narrow guard misses* in `docs/carry-your-invariant.md`, and asserts that the store accepts the bad append |
| DT-7: whether content for one adapter may hide in panels | HS-P0020 `checked-documentation-surface` | `checked-documentation-surface/_design.md:204-271` | resolved | Never hidden. Visible while small, its own page once large | `HIDDEN_MARKERS` in `xtask/src/lint_narrative.rs` refuses the markup, and no page has any |
| DT-8: where a safe aside ends and a constraint begins | HS-P0021 `page-need-discipline` | `page-need-discipline/_design.md:240-288` | resolved | A written rule: a test, five kinds of text that may never fold, and a list of permitted ways to fold that starts empty | `standards/pages/20-the-fold-line.md` holds the rule, and its list is still empty |
| DT-9: which reader the session watches first | HS-P0024 `comprehension-evidence` | `references/evaluation/phase-20/session-protocol.md:18-32`. `comprehension-evidence/_design.md:107` says that file records the choice, and it doesn't | resolved | The developer with a rule across two things | Not run yet. The reader session is #167 |
| DT-10: whether the API reference points outward once or often | HS-P0023 `reach-and-adapter-path` | `reach-and-adapter-path/_design.md:87-145` | resolved | Once at the front door, and again only where a reader is known to get stuck | The crate page and README open with the same link to the guide. See the second note below |

DT-9's evidence is the one that isn't in its owner's design document. `.bklg/` was frozen before
the choice was made, so it was written where phase 20's other artefacts live. The definition of
done rests on DT-9 in scenario 5, the reader session.

## Later facts that bear on a resolution

1. **DT-1 rejected arguing against the aggregate, and a later page does.**
   `docs/boundary-not-aggregate.md` arrived on 2026-10-10 under #176, for readers who already
   design with aggregates. It doesn't undo DT-1: the two pages that open the guide still start
   from the rule, and the new page links to the DT-1 heading. But DT-1's design says that the
   earlier model is named in one place, and it is now named in two. That was a choice made on
   its own issue.
2. **DT-10's design caps the pointers from the API reference at 20, and nothing counts
   them.** `SITE_LINKERS` in `xtask/src/site.rs` lists the surfaces that link into the guide,
   and a test fails when one of their links names a page that doesn't exist. It holds no
   limit, and it doesn't notice a linking file that isn't on the list.
3. **DT-5 covers this project's pages, and the README has a picture.** It shows where the
   stores sit and how they sync. It doesn't teach the change from aggregate to boundary, which
   is what DT-5 was about.

None of the three needs a decision now. They are here so that the next person to touch those
pages finds them.
