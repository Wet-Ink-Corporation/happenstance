# #764: the browser store in a real browser

## Goal

CI opens a real `OriginStorage` in headless Chromium and tests that storage: a log and its read model
outlive their page, a second opener gets `InUse`, and a sync goes on from its kept watermark.

## Constraints and non-goals

- A job of its own, not a gate step and not a required check.
- No conformance rule runs again. No change to the store or to its public API.
- Deleting a file from `OriginStorage` is the owner's decision, #812.

## Design

- `browser/origin_storage.rs` is an example target built as a `cdylib`, because Cargo builds one for no
  kind of test. It is in the crate, and not in `harness/`, so that the workspace gains no member.
- `browser/origin_storage.test.mjs` runs on Node's own test runner and drives Chromium with
  `playwright-core`. `wasm-bindgen-test` can run in a worker, and cannot close its own page.
- The hub is a second file in the same storage, so that it outlives the page with the log.
- Two test-only dependencies, `wasm-bindgen` and `wasm-bindgen-futures`. Both were in `Cargo.lock`.

## Progress

The store already worked, so each test was shown to fail by a change, 2027-01-02, Chromium 159:

| Change | What fails |
|---|---|
| `connect` opens in SQLite's memory and not in the browser's files | all three tests |
| `from_pool` looks for another exception name | the second opener: `Failed(..)`, not `InUse(..)` |
| the sync does not commit its watermark | the sync: `undefined !== 0` |
| the sync reads its watermark and does not use it | the sync: `1 !== 0` |

The last one passed at first. An edge with no watermark pulls the hub's log, finds its own events
there and sends nothing twice (ADR-0130), if one page holds them all. So the hub now gives and takes
two events at a time.

The independent review also found that the tests ran in a private window, which Chromium keeps in
memory. They now use a persistent profile, and the first one closes the browser and starts it again.

## Dependencies

`wasm-bindgen`, `wasm-bindgen-futures` and `playwright-core` are for the test only and need the
owner's yes before this merges.
