//! A SQLite event store and projection store for
//! [happenstance](happenstance_core), in a web browser.
//!
//! [`BrowserEventStore`] is the same log `happenstance-sqlite` keeps on a
//! server or a phone, in the same file format. It is a crate of its own because
//! that one moves its reads to a thread pool, and `wasm32-unknown-unknown` has
//! no threads.
//!
//! On `wasm32`, `OriginStorage` opens a log that is still there after the page
//! is reloaded. It is left out of a page built for another target, so it has no
//! link here:
//!
//! ```text
//! let storage = OriginStorage::take().await?;
//! let store = storage.open("orders.db")?;
//! store.append(&[Event::new("OrderPlaced", payload)?], None).await?;
//! ```
//!
//! [`BrowserProjectionStore`] keeps the read models built from that log, each
//! with how far it has got, so that a projection carries on after a reload where
//! it left off.
//!
//! What dropping an `append` future does is in the event store module's
//! `# Cancellation` section. The short answer is that it cannot be cancelled.
//!
//! # A log that was restored or copied
//!
//! Call [`BrowserEventStore::remint_identity`] on it before the first append.
//! Someone may restore an old browser profile, or an application may put a saved
//! file back. The log then gives out positions that the lost events had, and
//! without a new identity the two sets of events cannot be told apart. The store
//! cannot see that it was restored, so the application has to say so (VT-6).
//!
//! # Status
//!
//! Both stores pass their conformance suites, on this target and on the host, and
//! so does the log in the sync suites that ask something of a store. The suites
//! for a whole peer are not run here. `publish = false` means **not published
//! yet**: that is the owner's decision, and it waits for a test in a real
//! browser, which the last section describes.
//!
//! # Sync
//!
//! The `sync` feature, off by default, adds `happenstance-sync`'s `IngestStore`
//! and `WriteGroupStore` to [`BrowserEventStore`]. An `Edge` then runs over it,
//! and keeps its watermark in [`BrowserProjectionStore`]. The application
//! supplies what carries the messages.
//!
//! # Three choices, and what they rest on
//!
//! ## The driver is `rusqlite`
//!
//! `rusqlite` runs on `sqlite-wasm-rs`, which is SQLite's C source compiled for
//! this target. The alternative was to call `sqlite-wasm-rs` directly. That
//! means writing `unsafe` code for every statement, which this workspace
//! forbids, and it buys nothing: this crate and `happenstance-sqlite` read a row
//! the same way.
//!
//! Building it needs a `clang` that can target `wasm32`. The one Apple ships
//! cannot, so on a Mac install LLVM and set `CC_wasm32_unknown_unknown` to its
//! `clang`.
//!
//! ## The log is kept in the origin-private file system
//!
//! | Storage | Is the log there after a reload? | A second connection? |
//! |---|---|---|
//! | Memory | No. It goes with the page. | In the same worker, yes. |
//! | `IndexedDB` | Not at the moment `append` returns | Not used here. |
//! | Origin-private file system | Yes | In the same worker. A second tab is refused. |
//!
//! `IndexedDB` answers later, and SQLite asks its storage to write *now*. A
//! library that puts one on the other holds the pages in memory and writes them
//! afterwards. `append` would then report an event that a closed tab can still
//! lose, and the store would hand its position to another event.
//!
//! The origin-private file system has a handle that writes at once. Browsers
//! give it to a dedicated worker only, and to one opener at a time. So the log
//! lives in a worker, and one tab holds it: `OriginStorage::take` tells the
//! second tab so.
//!
//! In the conformance suite's words, one worker can open the log a second time
//! (`SECOND_HANDLE`). This storage has no locks between two connections, and its
//! own documentation asks for one connection to a database. Two stores are safe
//! all the same, because every store in the worker takes turns: one that is
//! called while another is at work refuses. Whether a log survives being closed
//! and opened again (`REOPEN`) is a property of the storage and not of this
//! crate: yes for the file system, no for memory.
//!
//! ## The gate runs the suites in memory
//!
//! `cargo xtask ci` runs every rule on `wasm32` in Node, over SQLite's in-memory
//! storage, and again on the host over a real file. The two between them cover
//! this crate's own code, because the storage is below SQLite and none of the
//! code here sees which one it is.
//!
//! What that leaves out is the file system itself, which exists only in a
//! browser. It was tried by hand in Chromium: a log written, the page reloaded,
//! the log and its read models read back, two connections in one worker, and a
//! second tab refused. Sync was not tried there.
//!
//! **Before this crate is published, a headless browser runs in CI** (#764). It
//! is a job of its own on Linux and not a step of the gate, because the gate
//! also runs on machines with no browser. It tests the file system and not the
//! rules over again: a log that outlives its page, a second opener refused, and
//! a sync that goes on after a reload. Until the crate is published, a fault
//! there reaches nobody, and the job would slow every change down.

#[cfg(target_arch = "wasm32")]
pub mod storage;

pub mod error;
pub mod event_store;
pub mod projection_store;

#[cfg(any(test, target_arch = "wasm32"))]
mod name;
mod query_sql;
mod row;
mod schema;
mod turn;

pub use error::{BrowserEventStoreError, BrowserProjectionStoreError};
pub use event_store::BrowserEventStore;
pub use projection_store::{BrowserBatch, BrowserProjectionStore};
#[cfg(target_arch = "wasm32")]
pub use storage::{OriginStorage, OriginStorageError};

/// The driver, for opening a [`Connection`](rusqlite::Connection) to hand to
/// either store, and for the values a [`BrowserBatch`] binds, with the version
/// this crate was built against.
pub use rusqlite;
