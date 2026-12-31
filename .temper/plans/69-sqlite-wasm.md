# #69: a SQLite event store for the browser

Owner approved 2026-12-31: the crate, unpublished, with `sqlite-wasm-rs` 0.6 and `sqlite-wasm-vfs` 0.3 as its only new dependencies.

- A real event store rather than `todo!()` bodies, so the suite answers the three 19a questions. Projection store: #70.
- `BrowserEventStore` over `Rc<RefCell<Connection>>`. Every call is synchronous inside one `poll`; no borrow outlives it.
- `query_sql.rs` is one builder for reads and conditions; the SQL and the tables are `happenstance-sqlite`'s (`tests/same_file_format.rs`).
- `storage.rs`, `wasm32` only: `OriginStorage::take` and `open`. Not reachable from Node, so checked by hand in Chromium.
- Gate: a seventh `WASM_TARGETS` row. Its build compiles C, so a machine whose C compiler cannot target `wasm32` skips it, and CI's Linux runner may not.
- Tests: the suite on both targets, the model family on the host, page edges, the shared file format, ES-23's statement.

## Progress

The suite's rules were the first tests, and failed to compile until the store existed. The store's own tests were written with the code. Two were then checked by breaking it:

- `check_lowest` made to pass everything: `an_event_below_the_first_position_is_an_error_and_not_passed_over` fails at its first assertion.
- A page cut by its size that no longer counts as cut: `a_read_of_large_events_returns_them_all` reads 8 events of 20.

A first review asked for the re-mint VT-6 needs, a refusal of names SQLite opens in memory, and the rest of what this commit's second half does. Not taken: a `wasm32` clippy or rustdoc row of its own (no adapter has one), because CI's Linux gate builds and runs the crate there.
