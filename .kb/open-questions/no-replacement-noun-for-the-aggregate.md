---
id: kb-open-question-no-replacement-noun-001
title: Does this library's vocabulary answer "what replaces the aggregate?", or does a reader still get stuck there?
kind: open_question
status: accepted
authority_tier: note
summary: >-
  Practitioners who move to dynamic consistency boundaries report that no settled noun replaces
  "aggregate". The documentation charter asked whether this project's own words answer that or
  reproduce it, and said that research can't tell. The guide now teaches query, tags, fold, guard
  and consistency boundary, and has a page for readers who design with aggregates, but no reader
  outside the project has been watched using any of it. What is not decided is whether a reader
  who knows aggregates can name the thing that replaced one after reading the guide, and whether
  the guide needs a single noun for it. Forced by phase 20's reader session (#167), or by the
  first outside report of the same confusion.
depends_on: []
related:
  - kb-playbook-declared-page-need-001
source_paths:
  - .bklg/docs-that-teach/initiative.md
  - .bklg/docs-that-teach/_discovery/distillation/personas-and-journeys.md
  - .bklg/docs-that-teach/_discovery/research/03-teaching-the-aggregate-to-boundary-shift-how-dcb-events-disi.md
  - docs/boundary-not-aggregate.md
  - docs/carry-your-invariant.md
  - references/evaluation/phase-20/session-protocol.md
last_reviewed: 2027-01-01
---

# Does this library's vocabulary answer "what replaces the aggregate?", or does a reader still get stuck there?

## What is true today

Research for the documentation work found three places where people get stuck on dynamic consistency
boundaries. One is that no settled noun replaces "aggregate"
(`.bklg/docs-that-teach/_discovery/research/03-teaching-the-aggregate-to-boundary-shift-how-dcb-events-disi.md`).
The charter asked whether this project's words answer that or reproduce it, and said that only a
session with a reader can tell (`.bklg/docs-that-teach/initiative.md:541-543`).

The guide has an answer on paper. It calls the protected set of events a *consistency boundary*,
and names the four steps that make one: tag, query, fold, guard (`docs/carry-your-invariant.md`).
`docs/boundary-not-aggregate.md` takes a reader who designs with aggregates through what the
aggregate did and what does it here. Neither page offers one noun for a design to be made of, in
the way a design used to be made of aggregates.

Nobody outside the project has been watched reading either page. The friction log is empty
(`references/evaluation/phase-20/friction-log.md`).

## What is not decided

- Whether a reader who knows aggregates can say, in their own words after reading the guide, what
  took the aggregate's place.
- Whether the guide needs one noun for it. *Decision model* is the nearest candidate, and the typed
  layer already has a type of that name.

An answer would be recognisable as a stumble in the friction log that turns on the missing word, or
as a session with such a reader and no such stumble.

## What forces it

Phase 20's reader session, #167. Its second closing question, what goes wrong if the program reads
too few events, asks for the idea without giving the reader the word. The session needs a reader who
has designed with aggregates to say anything here, and the log records whether they have. If the
reader it finds has not, this stays open.

Or the first outside report of the same confusion, whichever comes first.
