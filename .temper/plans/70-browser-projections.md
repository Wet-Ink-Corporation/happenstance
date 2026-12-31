# #70: a projection store for the browser

- `BrowserProjectionStore` over `Rc<RefCell<Connection>>`, like the event store. A batch is a list of statements, run in the commit's one transaction. Tables are `happenstance-sqlite`'s, checked by `tests/same_file_format.rs`.
- A batch belongs to the store that began it, by `Weak::ptr_eq`. A clone is the same store.
- `OriginStorage::open_projections`: the log's file or one of its own.
- Gate: an eighth `WASM_TARGETS` row, with the `conformance` feature on.
- Tests: the suite on both targets, foreign batches, wrong value counts, unreadable checkpoints, protection, and `run_projection` over both stores in one file.

## Changed on the way

`OriginStorage::connect` gave the application a connection of its own. In Chromium a store then wrote in the middle of a transaction held open there, and got `disk I/O error` while its write stayed: the storage has no locks. It is gone. `with_connection` lends the store's connection for one call, and undoes and reports a transaction left open.

Review found the same hole one step in: work lent the connection could call the log's store on the same file. `turn.rs` closes it. Every store in the worker shares one turn, and refuses with `Reentered` while another is at work. Also from the review: the connection is lent by shared reference, and a batch refuses statements that cannot write, so a `COMMIT` in one cannot end the store's transaction.

## Progress

Checked by breaking the code: no commit at the end, and an unknown authority read as live, failed 12 tests between them. `with_connection` without its `ROLLBACK`: `a_transaction_left_open_is_undone_and_reported` reads the row that was never committed.

A second review found that only `OriginStorage`'s stores shared the turn, and SQLite's in-memory storage in a browser has no locks either. The turn is now the thread's. Red: `no_other_store_runs_while_the_connection_is_lent`, with stores made by `new`, failed at `turn.rs:51` because the log answered.
