---
id: kb-decision-0131
title: A run whose projection's query changed stops until the view is started again, and PS-42 is minted provisional
kind: decision
status: accepted
authority_tier: decision
adr_id: ADR-0131
reversibility: low
phase: 21
supersedes: null
superseded_by: null
summary: >-
  Accepted by the owner on 2026-12-31, for #597. PS-25 gives a changed query a checkpoint of its
  own, which reads as a first run, so the runner replayed the log onto the rows the old query built:
  counters doubled and a dropped scope's rows stayed. Decided: the runner records each name's query
  under a third id, `name#query`, and a run with another query stops with `QueryChanged`, having
  applied nothing, until the application clears the view and resets the record. The port, PS-25's id
  and its goldens are unchanged. It costs one more checkpoint read a run. A view with no record
  adopts the first query it runs with. Mints PS-42.
depends_on:
  - kb-decision-0074
  - kb-decision-0102
  - kb-decision-0109
related:
  - kb-decision-0063
source_paths:
  - crates/happenstance/src/checkpoint/query_record.rs
  - crates/happenstance/src/checkpoint/pin.rs
  - crates/happenstance/tests/fan_out/query_changed.rs
  - spec/SPECIFICATION.md
last_reviewed: 2026-12-31
---

# A run whose projection's query changed stops until the view is started again, and PS-42 is minted provisional

**Accepted by the owner on 2026-12-31, for #597**, as "stop on any change". It adds to ADR-0074
decision 9 and changes nothing that record decided about the id.

## Context

ADR-0074 keyed a checkpoint on the projection's name and a digest of its query, so that a widened
query could not resume past events it was never handed. The changed query's id reads `NeverRun`,
and the next run starts at the beginning of the log.

Nothing clears the view before that replay. A row that counts is counted again. The rows of a scope
that was dropped stay. The run returns `Ok`. The documentation said so (#609), which left a silent
wrong answer to whoever had not read it.

The runner cannot clear the rows itself: the port has no generic delete (PS-9), and only the
application knows which rows are a view's.

It could not even tell a change from a first run. Under a changed query, both ids it derives, the
checkpoint and the source pin of ADR-0109, are new.

## Options

1. **Stop on any change (chosen).** The runner refuses until the application says the view has been
   cleared.
2. **Stop only when the old checkpoint has moved.** It needs the old id, which cannot be derived
   from the new query, so it still needs a record. It adds a case and saves nothing.
3. **Report the change and replay.** A report the caller may ignore, over rows already changed.
4. **Leave it documented.** What `0.9.0` does.

## Decision

1. **A third id, `name#query`.** It has no digest, so every query a name is run with finds it. A pin
   ends in sixteen hex digits after its `#` and `query` is not that, so the two never meet. Its
   position is a 63-bit mark of the query: PS-25's digest shifted right by one, as ADR-0109's mark
   is, so every SQL adapter here stores it exactly.
2. **The runner reads it first.** Another query's mark stops the run with
   `ProjectionError::QueryChanged`, naming the record and both marks. Nothing is read from the event
   store, nothing is applied, and nothing is committed. Both runners do this. In a fan-out it stops
   that view alone.
3. **A missing record is written**, with an empty commit (PS-21), before anything is read and after
   the other two checks have passed. A view an earlier release built is therefore adopted for the
   first query it runs with.
4. **The way out is two resets, in this order**, once every runner of the old query has stopped.
   First the new query's `checkpoint_id`, in case that query ran once before. Then `query_checkpoint_id`, with the view's deletes in the same batch. A
   crash between them leaves the view refusing, unless the record already names this query, so both
   steps are taken again before anything runs.
5. **A narrowed query can still keep its place.** ADR-0074's adoption stands: commit an empty batch
   under the new id at the old position, and reset the record too.
6. **PS-42 is minted `[PROVISIONAL]`.** PS-25 stays frozen as it is. Its rule reads the second
   query's id and finds `NeverRun`, which is still so. The test that carries the rule went on to
   run the second query, and now starts the view again first.

## Costs

- One more checkpoint read at the start of every run, and one more empty commit the first time.
- A projection whose `apply` is safe to repeat did not need clearing, and now needs the reset.
- One name has one query. Two projections that shared a name and differed in scope worked before,
  because their ids differed. The second to run is now refused, and needs a name of its own. A new
  name replays from the first event, so its old position has to be committed under the new id first.
  The old name's checkpoint is then marked `Rebuilding`, because a build that still used it would
  apply events to rows it shares with the new name, and nothing compares two names.
- The old query's checkpoint cannot be derived from the new query, so the way out leaves it. An old
  build that runs after the resets and before the new build's first run is adopted, and resumes over
  the emptied view. The documentation has the operator stop it first, and take the steps again from
  the old build to roll back.
- A query changed in the same deploy as this upgrade is not caught, because there is no record yet.
- Two queries share a mark with odds of about one in 2^63. The change would then go unnoticed.

It is a breaking change: a deployment that relied on the automatic replay stops instead. It ships in
`1.0.0-rc.1`, after `0.9.0`.

During a rolling deploy the new version is refused while the old one's record stands, and the old
one is refused once the new one has recorded its query. The record is read when a run starts, so it
does not stop a run under way, and between the resets and the new version's first run it stops
neither. One runner a name stays the operator's to guarantee.

## Flip

- Applications whose scopes change in ordinary running, as cases are taken on and closed, find the
  reset a burden. The answer is then a helper that does both resets, or a projection per scope, not
  a silent replay.
- A deployment that must run one name with two queries at once.
