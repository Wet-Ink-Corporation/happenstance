# #597: a run stops when its projection's query has changed

Decided by the owner, 2026-12-31: stop on any change; one name, one query.

## Shape
- A third id per projection, `name#query`, no digest. Its position is a 63-bit mark of the query (`QueryMark`), as
  `SourceMark` is of a store. PS-25's id, digest and goldens, and the frozen port, do not change.
- `bind_source` reads it first. Another mark: `ProjectionError::QueryChanged { record, recorded, found }`, nothing read
  from the event store, nothing written. No mark: written with an empty commit, before the pin.
- `query_checkpoint_id(&projection)` is public, beside `source_checkpoint_id`, because it is what a caller resets.

## Way out
1. Reset `checkpoint_id(&projection)`: this query may have run before, and its old checkpoint would resume over cleared rows.
2. Reset `query_checkpoint_id(&projection)` with the row deletes in the batch. A crash between the two still refuses.

## Behaviours to test
1. changed event types: refused, nothing applied, rows and checkpoints as they were (runner, fan-out)
2. changed scope: refused
3. reordered or repeated scopes: not refused
4. the way out rebuilds once, and going back to an earlier query rebuilds too
5. no record: adopted, for a fresh view and for one written before this release
6. a rebuild in progress and a changed source write no record
7. id length and the reserved prefix, and golden values for the mark

## Cost
One more checkpoint read per run.
