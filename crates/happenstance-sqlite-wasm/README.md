# happenstance-sqlite-wasm

A SQLite event store and projection store for
[happenstance](https://github.com/Wet-Ink-Corporation/happenstance) that run in a
web browser. An application can record events with no network and build its read
models from them, and both are still there after the page is reloaded.

> **Status: not on crates.io.** Both stores pass their conformance suites, and
> the log passes the sync suites for what a store does in a sync. The browser's
> own file system is tested in Chromium, and in no other browser.

## Which crate do I want?

- **A server, a desktop application or a phone?** Use
  [`happenstance-sqlite`](https://crates.io/crates/happenstance-sqlite). It keeps
  the same file format.
- **A browser?** This one.
- **A Cloudflare Durable Object?** Use
  [`happenstance-cloudflare`](https://crates.io/crates/happenstance-cloudflare).

## Use

Open the log in a dedicated worker. The browser gives out the files nowhere else.

```rust,ignore
use happenstance_core::{Event, EventStore};
use happenstance_sqlite_wasm::OriginStorage;

let storage = OriginStorage::take().await?;
let store = storage.open("orders.db")?;
store.append(&[Event::new("OrderPlaced", payload)?], None).await?;

// Read models, in the same file or in one of their own.
let models = storage.open_projections("orders.db")?;
// The read models' own tables: create them, and query them.
models.with_connection(|connection| connection.execute_batch(CREATE_TABLES))?;
```

Plan for these:

- **One tab at a time.** A second tab on the same site gets
  `OriginStorageError::InUse` until the first one closes.
- **The browser may clear it.** When the disk fills up, a browser can delete a
  site's storage. Ask it not to with `navigator.storage.persist()`.
- **Five files, for good.** The storage has room for five, and nothing deletes
  one. Do not put a version in a file's name: to build a read model again, reset
  it in the file it is in.
- **Everything runs on the worker's thread.** A long read holds up that worker,
  and not the page.

If a log was restored or copied, for example with an old browser profile, call
`remint_identity` on it before the first append. Its new events could otherwise
have the same identity as events of the original, and a peer that syncs with both
would drop one of them without a word.

## Sync

The `sync` feature, off by default, makes the log one end of a sync. It adds
`happenstance-sync`'s `IngestStore` and `WriteGroupStore` to `BrowserEventStore`,
so an `Edge` can run over it, and `BrowserProjectionStore` keeps the edge's
watermark. The application supplies what carries the messages, as
[Sync a device](https://github.com/Wet-Ink-Corporation/happenstance/blob/main/docs/sync-a-device.md)
shows. A sync runs on the worker's thread, between the application's own calls.

## Building

The build compiles SQLite's C source, so it needs a `clang` that can target
`wasm32`. The one Apple ships cannot. On a Mac, install LLVM and point
`CC_wasm32_unknown_unknown` at its `clang`.

## How it is tested

The repository's gate runs both conformance suites on `wasm32-unknown-unknown` in
Node, with SQLite's files in memory, and again on the host with a real file. It
runs the sync suites for a store the same way: ingest, write groups, no reused
identity after a restore, and a watermark that commits with its read model. The
suites for a whole peer do not run here, because this crate is not one. One more
test syncs a log with an in-memory peer, over a reload.

Node has no browser file system, so a CI job of its own tests that in headless
Chromium. A log and its read model outlive their page and the browser, a second
tab is refused until the first has closed, and a sync goes on from its kept watermark. To run it,
with the `wasm-bindgen` command at the version in `Cargo.lock`:

```console
cd crates/happenstance-sqlite-wasm/browser
npm ci && npx playwright-core install --only-shell chromium
npm run build && npm test
```

Firefox and Safari are not tested.

## Licence

MIT or Apache-2.0, at your option.
