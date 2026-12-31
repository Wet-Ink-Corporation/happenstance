//! A log exported to a file, and restored from it (#557). Behind the `backup`
//! feature.
//!
//! # What it is for
//!
//! An application whose log is the record needs a copy outside the store. An
//! [`Export`] writes the log as bytes you put wherever you keep files, a
//! [`BackupCheck`] says whether those bytes are whole, and a [`Restore`] writes
//! them into a new store, which keeps every event's identity, order and recorded
//! time, and the write groups and guards they arrived in. It runs over the two
//! ports replication already uses, [`WriteGroupStore`](crate::WriteGroupStore)
//! and [`IngestStore`](crate::IngestStore), so every store that can sync can be
//! backed up.
//!
//! It is not replication. Two live stores that should converge use
//! [`runner`](crate::runner).
//!
//! # A full copy, and what came after it
//!
//! The first file of a chain starts at the beginning of the log.
//! [`Export::following`] writes only what came after an earlier file, and names
//! that file by its checksum. [`Chain`] accepts a list of files only when each
//! follows the one before it, which is what rules out a gap and an overlap.
//!
//! ```
//! # #[cfg(not(feature = "memory"))]
//! # fn main() {}
//! # #[cfg(feature = "memory")]
//! # #[tokio::main(flavor = "current_thread")]
//! # async fn main() -> Result<(), Box<dyn core::error::Error>> {
//! use happenstance_core::{Event, EventStore};
//! use happenstance_sync::MemoryIngestStore;
//! use happenstance_sync::backup::{BackupCheck, Chain, Export, Exported, Restore};
//!
//! let live = MemoryIngestStore::new();
//! live.append(&[Event::new("Opened", &b"{}"[..])?], None).await?;
//!
//! // Sunday: the whole log. Each chunk goes to a file or an upload.
//! let mut sunday = Vec::new();
//! let mut export = Export::full(&live).await?;
//! let sunday_file = loop {
//!     match export.next().await? {
//!         Exported::Chunk(bytes) => sunday.extend(bytes),
//!         Exported::Done(file) => break file,
//!     }
//! };
//!
//! // Monday: only what came after Sunday's file.
//! live.append(&[Event::new("Deposited", &b"{}"[..])?], None).await?;
//! let mut monday = Vec::new();
//! let mut export = Export::following(&live, sunday_file.end()).await?;
//! while let Exported::Chunk(bytes) = export.next().await? {
//!     monday.extend(bytes);
//! }
//!
//! // To restore, check every file first. Nothing has been written yet.
//! let mut checked = Vec::new();
//! for file in [&sunday, &monday] {
//!     let mut check = BackupCheck::new();
//!     check.feed(file)?;
//!     checked.push(check.finish()?);
//! }
//! let chain = Chain::new(checked)?;
//!
//! // Then read them again, into a new store.
//! let restored = MemoryIngestStore::new();
//! let mut restore = Restore::new(&restored, chain);
//! for file in [&sunday, &monday] {
//!     restore.feed(file).await?;
//! }
//! assert_eq!(restore.finish().await?.appended, 2);
//! # Ok(())
//! # }
//! ```
//!
//! # What a restore promises
//!
//! * **A damaged or incomplete file writes nothing.** [`Restore`] takes a
//!   [`Chain`], a [`Chain`] takes [`BackupFile`]s, and only a finished check or a
//!   finished export makes one. So the type checker is what stops a restore from
//!   skipping the check. The check hashes the bytes and keeps only the
//!   last few, so its memory does not grow with the file.
//! * **The target is a new store, or the same restore again.** Before its first
//!   write a restore compares what the target holds with the backup from the
//!   start. An empty store passes. So does one an interrupted restore left part
//!   way, and running it again finishes the job. A store that differs anywhere is
//!   refused. One that already holds the whole backup and more is left as it is,
//!   and [`Restored::store_goes_on`] says so.
//! * **It can check and not write.** [`Restore::comparing`] walks the same bytes
//!   against a store and reports the first event that differs or is missing.
//!
//! # What it does not promise
//!
//! * **Any store can take any file.** A write is restored whole, so the target
//!   must take one as large, with as many tags and as much data, as the store
//!   that was backed up. The same kind of store always does. Otherwise the
//!   restore can stop part way with
//!   [`ExceedsStoreLimit`](crate::IngestError::ExceedsStoreLimit), and stops
//!   there again if it is repeated.
//! * **Who wrote the file.** The checksum says that a file is whole, not that it
//!   is yours. Restore only files kept where nobody else can write: one made on
//!   purpose can hold false events, and can make a restore hold the whole file
//!   in memory.
//! * **Positions can differ.** Order is kept and gaps close up, so a checkpoint
//!   kept beside the old store means nothing in the new one: rebuild read models
//!   from the start.
//! * **A write is restored whole, one after another.** On Postgres and Neon,
//!   writes made before `0.9.0` may have interleaved their positions. Each comes
//!   back whole, in the order replication forwards them.
//! * **Removed events.** A store records the identity of an event deleted from
//!   it, so that a sync peer cannot bring it back (SY-40). Neither port exposes
//!   that record, so it is not in the file: a peer that still holds a removed
//!   event can hand it to the restored store. And a file made before an erasure
//!   still holds what was erased.
//! * **Encryption and compression** are left to whatever stores the file.
//!
//! # The restored store is a new origin
//!
//! It mints under a [`StoreId`](happenstance_core::StoreId) of its own and holds
//! every restored event under the old one, so it needs no re-mint. A
//! point-in-time restore is the opposite case: the store keeps its old identity
//! and must be re-minted (VT-6). After one, [`Export::following`] refuses to
//! continue the old chain, with [`ExportError::StoreChanged`]: start again with
//! [`Export::full`]. If the re-mint was forgotten nothing can tell, and the next
//! incremental file can silently leave events out.
//!
//! # The file, version 1
//!
//! This layout is permanent. A later version of the format gets a new number,
//! and every later build of this crate keeps reading version 1. It is written
//! out by hand and not derived, because a derive would let a change to a Rust
//! type change the file.
//!
//! Integers in the header and the trailer are fixed-width and little-endian. A
//! *varint* is an unsigned LEB128 integer of at most 64 bits in its shortest
//! form: seven bits a byte, the lowest first, the top bit set on every byte but
//! the last. A *text* is a varint length and that many bytes of UTF-8. A *blob*
//! is a varint length and that many bytes. A position is never 0, so 0 says
//! "none" wherever a position is optional.
//!
//! **Header**, 67 bytes:
//!
//! | Bytes | Field |
//! |---|---|
//! | 8 | `89 48 50 53 42 0D 0A 1A`, which is `HPSB` with the guards PNG uses against text-mode copies |
//! | 2 | the version, 1 |
//! | 16 | the [`StoreId`](happenstance_core::StoreId) of the exporting store |
//! | 1 | 0 if the file starts at the beginning of the log, 1 if it follows another file |
//! | 8 | the position it starts after; 0 at the beginning |
//! | 32 | the checksum of the file it follows; all zero at the beginning |
//!
//! **One record for each write group**, ascending by its first position:
//!
//! * the length of the rest of the record: varint, never 0
//! * the group's first position: varint
//! * the guard: the number of clauses, varint, 0 for no guard. For each clause:
//!   * its `after` position: varint, 0 for none
//!   * the number of query items: varint, 0 for a query that matches everything.
//!     For each item, a varint count of event types and each as a text, then a
//!     varint count of tags and each as a text. Types and tags are in ascending
//!     order of their bytes, and none comes twice
//! * the number of events: varint, never 0. For each event:
//!   * its origin: one byte, 0 for the exporting store, or 1 and then the 16
//!     bytes of another [`StoreId`](happenstance_core::StoreId), never the
//!     exporting store's own
//!   * its position at that origin: varint
//!   * when it was recorded, in milliseconds since 1970: 8 bytes, signed
//!   * its type: text
//!   * its tags: a varint count, then each as a text, in ascending order of their
//!     bytes, and none twice
//!   * its metadata: one byte, 0 for none, or 1 and then a blob
//!   * its data: blob
//!
//! **Trailer**, 65 bytes:
//!
//! | Bytes | Field |
//! |---|---|
//! | 1 | 0, where the length of another record would be |
//! | 8 | how many groups the file holds |
//! | 8 | how many events the file holds |
//! | 8 | the position the next file starts after: the first position of the last group, or this file's own start if it holds none |
//! | 32 | SHA-256 of every byte before this field |
//! | 8 | `48 50 53 42 45 4E 44 0A`, which is `HPSBEND` and a line feed |

mod chain;
mod check;
mod error;
mod export;
mod format;
mod read;
mod record;
mod restore;

pub use chain::{BackupEnd, BackupFile, Chain};
pub use check::BackupCheck;
pub use error::{ChainError, ExportError, FileError, RestoreError};
pub use export::{Export, Exported};
pub use format::FILE_VERSION;
pub use restore::{Restore, Restored};
