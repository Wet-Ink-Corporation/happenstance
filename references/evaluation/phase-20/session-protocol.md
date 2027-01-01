# The protocol for phase 20's reader session

Written 2027-01-01 for #164 (`HS-P0024`, story `dt9-and-fixed-protocol`), before anyone was asked to
take part. It fixes who the reader is, what they are asked to do, how the session is run and how hard
each stumble is marked. [`friction-log.md`](friction-log.md) records the session and copies from this
file. (That file lands with #165.)

**Everything here is settled before the first candidate is approached.** That is what shows the
protocol was not written to fit what the reader did. The check is this file's commit date against the
session date in the log. Until someone is approached the owner may change any of it. Afterwards, a
change needs a dated note at the end of this file, and never an edit above it.

An unattended session made these choices under the owner's authorisation of 2027-01-01. The owner has
not reviewed them one by one.

The story's spec names `.bklg/` paths. Those are frozen, so phase 20's artefacts live here instead.

## DT-9 — which persona the comprehension session walks

The session walks **a Rust developer who has a rule that spans two things, and wants to write it
correctly with this library at the first real attempt and know why it holds.** The older documents
call this reader the application author.

| Item | Chosen shape | Rejected (and why) | Evidence | Resolves |
| --- | --- | --- | --- | --- |
| The reader | The developer with a rule across two things | **The developer who has twenty minutes to decide whether to depend on this:** their decision ends before any code is written, so the session could not show whether the docs teach. The start of this session still passes over the same front page. **The developer who wants to know why the storage contract is shaped as it is:** their reading is the contract's source and records, which are what disqualify a reader below, so almost nobody eligible exists. The claim that no outside adapter exists is also the thinnest evidence of the three | [`personas-and-journeys.md`](../../../.bklg/docs-that-teach/_discovery/distillation/personas-and-journeys.md), personas 1 to 3 and *Risks*. The documentation's opening path, which #203 needs walked on the release candidate, is written for this reader | DT-9 |
| How understanding is checked | **Paraphrase:** the reader says in their own words why the rule holds | **Plus-minus** (mark each passage + or −) measures trust in a page, which is the twenty-minute reader's goal. **Task-based** alone shows that they finished, and this reader's fear is a program that runs and is quietly wrong | The [persona study](../../../.bklg/docs-that-teach/_discovery/distillation/personas-and-journeys.md) pairs this reader with paraphrase. Research 04's *Implications* pairs them with a task. The fear named in the study decides it | DT-9 |

The task below is still a real one, because a paraphrase with no program behind it is an opinion. The
paraphrase is what is judged.

**For the hand-off, to lift as it stands once the session has run:** *One persona has been directly
observed, the application author. The evidence for the evaluator, the adapter author and the edge
developer remains inferred.* The edge developer is the fourth persona that
[phase 22](../../../runbook/phases/22-docs-site.md) added when it reconciled the two earlier sets.

## The scenario

Read this to the reader, and give it to them in writing:

> You are building a booking system for shared meeting rooms, where a room can't be booked twice for
> the same hour and nobody may hold more than three bookings in a day. Using the happenstance library,
> write a small Rust program that makes a booking only when both rules allow it, even if someone else
> books at the same moment.

The documentation's own examples use courses, seats and students. This one doesn't, so the reader has
to carry the idea over rather than copy it.

## What the reader starts with

- A machine with Rust 1.97.1 or newer, an editor they know and a browser.
- The release candidate on crates.io, by its full version. The facilitator gives the version, because
  `cargo add` does not pick a pre-release by itself.
- The crate's page on crates.io as the first page open. From there they go where they like, the web
  included. What they search for is part of the record.

They are not pointed at a page, the repository or a person.

**They may use an AI assistant as they do at work.** Ryan decided this on 2027-01-01, because most
people who use the library will. So the documentation has to work through an assistant as well as
straight from the page, and the session looks at both:

- The assistant stays visible in the recording or on the shared screen, and the reader keeps the
  conversation. The log names the tool and the model.
- When the assistant gets the library wrong, that is a stumble like any other, marked by what it cost
  the reader. The entry says whether the assistant had opened the documentation, and which page or
  version, or answered from memory. It also says who noticed the mistake.
- The reader answers the three questions alone, in their own words. They are responsible for the
  program, so what they understand is still what is judged.

The cost is that a reader who leaves the reading to the assistant shows less about the pages. The log
says how much of the documentation the reader read for themselves.

## How the session runs

1. The facilitator reads the scenario, says that the documentation is being tested and not them, and
   says that they may stop at any time. Stopping is a finding and not a failure.
2. The reader works for up to ninety minutes and thinks aloud.
3. At the end, or when they stop, the facilitator asks three questions and writes the answers down
   word for word:
   - Why can't two people book the last free hour at once in your program?
   - Your program reads some events before it writes. What would go wrong if it read too few?
   - What would you have to change if a third rule were added?
4. The facilitator does not help. If they must, the help is an entry of its own in the log, with its
   time. A log with no such entry says that there was none.

### When nobody is watching

The reader may record their screen and voice and work alone, when a call would put them on the spot.
Everything above holds, with these changes:

- They get [`reader-sheet.md`](reader-sheet.md) in place of the facilitator's introduction. It carries
  the scenario. They keep the ninety minutes themselves.
- They get [`reader-questions.md`](reader-questions.md) at the same time, and open it only when they have
  finished. They answer aloud, in the same recording, so the recording shows when it was opened.
- The facilitator writes the log while watching the recording for the first time, and marks each
  stumble at that moment. Watching again to copy a quote is fine. Changing a mark is not.
- The facilitator doesn't talk to the reader about the library until the log is written.

What this gains is that help can't slip in. What it loses is that nobody can say "keep talking" when
the reader goes quiet. A silence of more than two minutes is written in the log as what was on the
screen, with no guess at what the reader was thinking.

The recording is not committed. The log says who keeps it. If it is lost or stops early, the log says
what is missing.

**Narration is concurrent: the reader thinks aloud while working.** What this session looks for is the
moment the reader turns the wrong way, and people forget or tidy those afterwards. The cost is known.
Thinking aloud makes a task take about 17–20% longer, so **elapsed time is not comparable between
sessions** and must not be quoted as a measure of the documentation. The times in the log only order
the entries.

## The severity scale

Jakob Nielsen's 0 to 4. The facilitator marks each stumble when it is written down, and never
afterwards. The mark is always the number and the word, so that it survives plain text, a diff and a
screen reader.

| Mark | Meaning |
| --- | --- |
| `0 not a problem` | Noted, and it cost the reader nothing |
| `1 cosmetic` | Noticed, and no time lost |
| `2 minor` | Slowed the reader, who recovered alone |
| `3 major` | Took the reader a long time, or left them with a wrong idea they later corrected |
| `4 catastrophe` | Stopped the reader, or left them with a wrong idea at the end |

Nielsen's scale is about usability problems. The second half of marks 3 and 4, a wrong idea, is what
this project adds, because that is the harm a documentation page does.

## Who can't be the reader

Each line can be answered yes or no by the reader, without asking anything further. One yes
disqualifies.

- You wrote or reviewed any part of this library, its documentation or its website.
- You have read source code under `crates/` in its repository.
- You have read anything under `.kb/`, `references/`, `runbook/`, `spec/` or `.bklg/` there.
- You have been told how the library works by someone who worked on it.
- You have used the library before.

The reader must also be comfortable writing Rust, and must know what event sourcing is, as far as
"state is worked out from stored events". Knowing dynamic consistency boundaries is not required, and
the log records whether they did. Someone who knows neither event sourcing nor DCB is outside this
documentation's audience.

A relative, friend or colleague of somebody who worked on the library may be the reader if no line
above rules them out. The log states the relationship, because it may make them kinder.

The log records one verdict: `eligible`, `ineligible` or `ineligible-but-used-anyway`. The third means
that **the session has not met its bar**, and the log says so and names the line that was broken. The
bar is never moved to fit the person found.

Put the lines to the reader as written and record the answers as given. Don't help them to a "no".

## The log's path and headings

`references/evaluation/phase-20/friction-log.md`, with these headings in this order: `Status`,
`Scenario`, `Session record`, `Severity scale`, `Chronological record`, `Dispositions index`,
`Scope of the claim`, `Hand-off`. Stumbles are `FL-001`, `FL-002` and so on, in the order they
happened. An id and its heading never change once written, because other files will link to them.

## A dry run by the authors

Optional. Before spending a reader's time, whoever wrote the pages may walk them with the four
questions of a cognitive walkthrough: will the reader know what to try, see that it is there, connect
it with what they want, and see that it worked? The answers are guesses about defects. Nothing found
only this way is evidence, and it stays provisional until the session confirms it.

## Changes after the first candidate was approached

None.
