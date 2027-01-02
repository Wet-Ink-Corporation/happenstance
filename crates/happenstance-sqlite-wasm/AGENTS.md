# happenstance-sqlite-wasm

## Purpose

An event store and a projection store on SQLite in a web browser, in the same
file format as `happenstance-sqlite`. It is a crate of its own because that one
moves reads to a thread pool, and `wasm32-unknown-unknown` has no threads. The
crate root (`src/lib.rs`) says why the driver, the storage and the tests are what
they are.

## Layer

An adapter, `publish = false` until the owner decides otherwise (#812:
whether a file can be deleted is to be settled first). Inside: `event_store` and
`projection_store` use `schema`, `row`, `query_sql` and `turn`; `storage`
(`wasm32` only) opens both on the origin-private file system.

## Allowed dependencies

- Workspace: `happenstance-core`; `happenstance-sync` behind the `sync` feature.
- Third-party: `futures-core`, `rusqlite`, `thiserror`; on `wasm32` also
  `sqlite-wasm-rs` and `sqlite-wasm-vfs`. Adding any other is an owner decision.
- For tests only: the two testkits, `happenstance`, `tokio`, `wasm-bindgen-test`,
  and for `browser/` `wasm-bindgen`, `wasm-bindgen-futures` and, from npm,
  `playwright-core`.
- Never another adapter, `happenstance-sqlite` included. `same_file_format.rs`
  compares the two sources instead.

## Public surface

`src/lib.rs` re-exports `BrowserEventStore`, `BrowserProjectionStore`,
`BrowserBatch`, the error types, `rusqlite` and, on `wasm32`, `OriginStorage`
with its error. The features are `conformance` (for the suites only) and `sync`.

## Error types

`BrowserEventStoreError`, `BrowserProjectionStoreError` and `OriginStorageError`,
all `thiserror` enums. Both store errors say when a store was called while
another was at work, and when a stored row is one no append could have written.

## Invariants

- No `.await` in `append`, `commit` or `reset`. Each finishes in one `poll`, so
  dropping the future cannot leave half a write (ES-23).
- Every call takes the worker's one `Turn` first and refuses if another store has
  it. The browser's storage has no locks between connections.
- `append` returns only once the events are where a reload finds them, so the log
  is never kept in `IndexedDB`.
- The tables and the SQL are `happenstance-sqlite`'s. Change both or neither.
- No `unsafe`, which is why the driver is `rusqlite`.

## Test strategy

Every suite runs twice: on the host over a file (`conformance.rs`,
`projections.rs`, `sync.rs`) and on `wasm32` in Node over memory (`browser_*.rs`).
`xtask/src/proof.rs` counts the rules of the second run, so a new `browser_*.rs`
target needs a row there.

Node has no origin-private file system. `browser/` tests `storage.rs` in headless
Chromium, in CI's `browser` job and not in `cargo xtask ci`. Run it after a change
to `storage.rs`; the README has the commands. `npm test` runs what `npm run build`
made last, so build first.

## Do not

- Publish it, or remove `publish = false`, without the owner.
- Move reads to another thread, or hold a borrow of the connection across calls.
- Say a browser test passed when only the Node run did.

## Decisions

`.temper/plans/69-sqlite-wasm.md`, `70-browser-projections.md` and
`728-browser-sync.md`. The owner approved the crate, unpublished, and its two new
dependencies on 2026-12-31.
