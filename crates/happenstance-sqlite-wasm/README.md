# happenstance-sqlite-wasm

A SQLite event store for
[happenstance](https://github.com/Wet-Ink-Corporation/happenstance) that runs in
a web browser. An application can record events with no network, and they are
still there after the page is reloaded.

> **Status: not finished, and not on crates.io.** The event store passes the
> conformance suite. There is no projection store yet
> ([#70](https://github.com/Wet-Ink-Corporation/happenstance/issues/70)) and no
> sync support.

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
```

Three things to plan for:

- **One tab at a time.** A second tab on the same site gets
  `OriginStorageError::InUse` until the first one closes.
- **The browser may clear it.** When the disk fills up, a browser can delete a
  site's storage. Ask it not to with `navigator.storage.persist()`.
- **Everything runs on the worker's thread.** A long read holds up that worker,
  and not the page.

If a log was restored or copied, for example with an old browser profile, call
`remint_identity` on it before the first append. Its new events could otherwise
have the same identity as events of the original, and a peer that syncs with both
would drop one of them without a word.

## Building

The build compiles SQLite's C source, so it needs a `clang` that can target
`wasm32`. The one Apple ships cannot. On a Mac, install LLVM and point
`CC_wasm32_unknown_unknown` at its `clang`.

## How it is tested

The repository's gate runs every event store rule on `wasm32-unknown-unknown` in
Node, with SQLite's files in memory, and again on the host with a real file. The
browser's own file system is not in the gate. It was checked by hand in Chromium:
a log written, the page reloaded, the log read back, two connections in one
worker, and a second tab refused.

## Licence

MIT or Apache-2.0, at your option.
