//! What one pull holds in memory (#566): a log of events at the payload
//! ceiling, and the wasm memory answering one pull over it takes.
//!
//! The isolate a deployed object runs in has 128 MB. Local `workerd` does not
//! enforce that, so nothing here fails by running out: the growth is measured
//! and `test/pull-memory.test.ts` holds it to a number.
//!
//! WebAssembly memory grows and is never given back, so its size after a pull,
//! less its size before, is how far past the instance's earlier high-water mark
//! the pull went. It is an under-count of what the pull held, by three things:
//!
//! * memory the instance had freed before the pull and the pull used again,
//!   which is what seeding one payload at a time left behind;
//! * the JavaScript copy of the row being read, one row at a time;
//! * the reply. The pull is asked of [`StoreSyncPeer`] and not over HTTP, so
//!   encoding the batch and copying it out are not in the number. Those are
//!   bounded by the peer's `max_batch_bytes`, which is not what #566 is about.

use core::fmt;

use happenstance_cloudflare::happenstance_sync::{StoreSyncPeer, SyncPeer};
use happenstance_cloudflare::{CloudflareEventStoreError, CloudflareIngestStore};
use happenstance_core::{AppendError, Event, EventStore, InvalidEventType};
use happenstance_testkit::Fixture;

use crate::fixture::WorkerdFixture;
use crate::sync_mount::wide_limits;

/// What one pull took and what it answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pulled {
    /// How far the instance's memory grew, in bytes.
    pub grew: usize,
    /// The events the pull handed back.
    pub events: usize,
    /// Their payload bytes.
    pub payload: usize,
}

/// How the peer under measurement fails.
type PullError = <StoreSyncPeer<CloudflareIngestStore, CloudflareIngestStore> as SyncPeer>::Error;

/// Why a seed or a pull did not happen.
#[derive(Debug)]
pub enum MemoryFault {
    /// The adapter declares no payload ceiling to seed at.
    NoCeiling,
    /// The harness's own event was refused.
    Event(InvalidEventType),
    /// The adapter failed an append.
    Append(AppendError<CloudflareEventStoreError>),
    /// The pull failed.
    Pull(PullError),
}

impl fmt::Display for MemoryFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCeiling => f.write_str("the adapter declares no payload ceiling"),
            Self::Event(err) => write!(f, "the harness's event: {err}"),
            Self::Append(err) => write!(f, "the append: {err}"),
            Self::Pull(err) => write!(f, "the pull: {err}"),
        }
    }
}

impl core::error::Error for MemoryFault {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::NoCeiling => None,
            Self::Event(err) => Some(err),
            Self::Append(err) => Some(err),
            Self::Pull(err) => Some(err),
        }
    }
}

/// Appends `events` events, each at the payload ceiling and each its own write.
///
/// One at a time, so that seeding holds one payload and leaves the memory
/// high-water mark where a small object's would be.
///
/// # Errors
///
/// [`MemoryFault`] if the store refuses an event or fails an append.
pub async fn seed(store: &CloudflareIngestStore, events: usize) -> Result<(), MemoryFault> {
    let ceiling =
        <WorkerdFixture<'static> as Fixture>::MAX_EVENT_DATA_LEN.ok_or(MemoryFault::NoCeiling)?;
    for _ in 0..events {
        let event = Event::new("AtTheCeiling", vec![0_u8; ceiling]).map_err(MemoryFault::Event)?;
        store
            .append(&[event], None)
            .await
            .map_err(MemoryFault::Append)?;
    }
    Ok(())
}

/// Answers one pull from the start of the log under the wide mount's limits,
/// the most events a pull here may ask for, widened to admit one event at the
/// payload ceiling.
///
/// # Errors
///
/// [`MemoryFault`] if the pull fails.
pub async fn pull(store: &CloudflareIngestStore) -> Result<Pulled, MemoryFault> {
    let mut limits = wide_limits();
    limits.max_event_bytes = limits.max_batch_bytes;
    // Cheap handles: a clone is two `Rc` bumps.
    let peer = StoreSyncPeer::with_limits(store.clone(), store.clone(), limits);
    let before = linear_memory();
    let pulled = peer.pull(None).await.map_err(MemoryFault::Pull)?;
    let grew = linear_memory().saturating_sub(before);
    Ok(Pulled {
        grew,
        events: pulled.batch.events().count(),
        payload: pulled.batch.payload_len(),
    })
}

/// The instance's WebAssembly memory, in bytes: its size in pages of 64 KiB.
#[cfg(target_arch = "wasm32")]
pub(crate) fn linear_memory() -> usize {
    core::arch::wasm32::memory_size::<0>().saturating_mul(65_536)
}

/// Natively there is no such memory. The module compiles there because the
/// harness's own tests do, and its routes are only ever reached under
/// `workerd`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const fn linear_memory() -> usize {
    0
}
