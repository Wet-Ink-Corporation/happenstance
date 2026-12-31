# #453: a projection store in the Durable Object's own SQLite

## Goal

Read models beside the log, in one Durable Object: a batch's rows and the checkpoint commit in one
`transactionSync`, and can commit in one transaction with an append (#555).

## Constraints and non-goals

- The port is frozen (ADR-0063). Nothing in `happenstance-core` changes.
- Additive, behind the off-by-default `projection-store` feature.
- Not merged before `v0.9.0` is tagged. The projection batch read is not in 0.9.0's agreed scope.
- No restore, export or deployed run here (#451, #557, #559).

## Design

- The batch is an owned list of steps, because `transactionSync`'s callback is synchronous and the
  runner awaits between events. A step is a statement or a closure (`push_step`), and a closure is
  how a projection reads its own earlier writes. The batch answers no reads (PS-12's no-read arm).
- `Transactions` moves out of the ingest store so both stores share it.
- `commit_sync`, `checkpoint_sync` and `batch` are the port without the `async`.
- `CloudflareEventStore::is_violated_sync` answers "has this projection missed an event it wants?".
  An earlier draft had `head_sync` instead, to compare with the checkpoint. The independent review
  showed that one unrelated event at the tail leaves those two different for good.
- A failed step is reported by its index in the batch (`AtStep`).

Alternatives: a `batch.query` that replays the queue in a rolled-back transaction (correct, and
bills the queue's row writes again for every read); an async `storage.transaction` held open across
`apply` (blocks the object across awaits); writing eagerly (breaks PS-4 and PS-5).

## Tests

The conformance family on the shim and on `workerd`; commits, steps, schema and the append beside
the adapter; `with-the-append`, `wrong-arity` and an eviction pair on `workerd`.

## Progress

- The suite was written with the store, so there is no red run from before the store existed.
- Instead, breaking the store: with the batch run outside the transaction, 7 tests failed on the
  shim and 4 on `workerd` (`failed_commit_leaves_both_unchanged`,
  `commit_rejects_a_regressing_position`, `with-the-append`, `wrong-arity`).
- Review findings: F1 to F9 fixed except the manifest `description` in F7, which `xtask` holds equal
  to the text of the reserved crate name.
- Second review, N1: the store refused positions past 2^53 - 1, and `run_projection` first commits a
  63-bit fingerprint. Red run before the fix, on the shim, with `tests/runner.rs`:
  `the runner reaches the end of the log: RecordSource(Store(PositionOutOfRange { position:
  SequencePosition(3816876876481657584) }))`, 2 failed of 2. The position is now stored as text.
- N1 replaced one of this branch's own tests, `a_position_past_the_safe_range_is_refused`, which
  asserted the defect, by `a_position_past_the_safe_range_is_kept_exactly`. It was never on `main`.
- N2: the documentation says what a query narrower than the projection does. A public function that
  returns the projection's query is a public API choice for the owner, left to an issue.
- Merge with 0.9.0 (2026-12-31), found by review: `main` had gained a test that lists the public
  modules a consumer uses (#578), and it failed for `projection_store`. The module is public on
  purpose, so its name joins the expected list; that is the answer the test asks for. `main` also
  gained a 20th projection rule (#672), which this store passes; the counts and floors now say so.
