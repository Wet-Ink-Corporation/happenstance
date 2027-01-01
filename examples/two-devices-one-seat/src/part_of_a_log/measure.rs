//! What a second copy of a slice takes on disk.

use std::fs;
use std::path::Path;

use happenstance::EventStore;
use happenstance_sqlite::event_store::SqliteEventStore;

use super::budget::{Area, nothing_spent};
use super::error::PartError;
use super::world::{SliceStore, log};

/// Payload bytes in each event.
const PAYLOAD: usize = 200;

/// How many events one append writes.
const WRITE: usize = 10;

/// Two logs on disk, after every handle on them is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sizes {
    /// Events in the hub.
    pub hub_events: usize,
    /// The hub's file, in bytes.
    pub hub_bytes: u64,
    /// Events in the slice store: half of the hub's.
    pub slice_events: usize,
    /// The slice store's file, in bytes.
    pub slice_bytes: u64,
}

/// Writes `pairs` pairs of ten-event appends to a hub under `dir`, one in each
/// area, feeds the shop's half to a slice store, and measures both files.
///
/// # Errors
///
/// Any [`PartError`] writing, feeding or reading the files.
pub async fn storage(dir: &Path, pairs: usize) -> Result<Sizes, PartError> {
    let (hub_file, slice_file) = (dir.join("hub.db"), dir.join("slice.db"));
    let hub = SqliteEventStore::open(&hub_file)?;
    for _ in 0..pairs {
        for area in [Area::Shop, Area::Payroll] {
            let event = nothing_spent(area, PAYLOAD)?;
            EventStore::append(&hub, &vec![event; WRITE], None).await?;
        }
    }
    let mut slice = SliceStore::open(&slice_file, &hub, Area::Shop, None)?;
    slice.feed().await?;
    let hub_events = log(&hub).await?.len();
    let slice_events = log(slice.store()).await?.len();
    // SQLite folds the write-ahead log into the file when the last handle
    // closes, so the sizes are read after that.
    drop(slice);
    drop(hub);
    Ok(Sizes {
        hub_events,
        hub_bytes: fs::metadata(&hub_file)?.len(),
        slice_events,
        slice_bytes: fs::metadata(&slice_file)?.len(),
    })
}
