//! What one pull holds in memory (#566): a log of events at the payload
//! ceiling, and the wasm memory answering one pull over it takes.
//!
//! The isolate a deployed object runs in has 128 MB. Local `workerd` does not
//! enforce that, so nothing here fails by running out: the growth is measured
//! and `test/pull-memory.test.ts` holds it to a number.
//!
//! WebAssembly memory grows and is never given back, so its size after a pull,
//! less its size before, is the most the pull held at once beyond what the
//! instance had already used. That counts the rows Rust holds. It does not count
//! the JavaScript copy of the row being read, which is one row at a time.

use happenstance_cloudflare::CloudflareIngestStore;
use happenstance_cloudflare::happenstance_sync::{StoreSyncPeer, SyncPeer};
use happenstance_core::{Event, EventStore};
use happenstance_testkit::Fixture;

use crate::fixture::WorkerdFixture;
use crate::sync_mount::wide_limits;

/// Bytes in one page of WebAssembly memory.
const WASM_PAGE: usize = 65_536;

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

/// Why a seed or a pull did not happen.
#[derive(Debug)]
pub struct MemoryFault(String);

impl core::fmt::Display for MemoryFault {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

impl core::error::Error for MemoryFault {}

/// Appends `events` events, each at the payload ceiling and each its own write.
///
/// One at a time, so that seeding holds one payload and leaves the memory
/// high-water mark where a small object's would be.
///
/// # Errors
///
/// [`MemoryFault`] if the store refuses an event or fails an append.
pub async fn seed(store: &CloudflareIngestStore, events: usize) -> Result<(), MemoryFault> {
    let Some(ceiling) = <WorkerdFixture<'static> as Fixture>::MAX_EVENT_DATA_LEN else {
        return Err(MemoryFault(
            "the adapter declares no payload ceiling".into(),
        ));
    };
    for _ in 0..events {
        let event = Event::new("AtTheCeiling", vec![0_u8; ceiling])
            .map_err(|err| MemoryFault(err.to_string()))?;
        store
            .append(&[event], None)
            .await
            .map_err(|err| MemoryFault(err.to_string()))?;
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
    let pulled = peer
        .pull(None)
        .await
        .map_err(|err| MemoryFault(err.to_string()))?;
    let grew = linear_memory().saturating_sub(before);
    Ok(Pulled {
        grew,
        events: pulled.batch.events().count(),
        payload: pulled.batch.payload_len(),
    })
}

/// The instance's WebAssembly memory, in bytes.
#[cfg(target_arch = "wasm32")]
fn linear_memory() -> usize {
    core::arch::wasm32::memory_size::<0>().saturating_mul(WASM_PAGE)
}

/// Natively there is no such memory. The module compiles there because the
/// harness's own tests do, and its routes are only ever reached under
/// `workerd`.
#[cfg(not(target_arch = "wasm32"))]
fn linear_memory() -> usize {
    0_usize.saturating_mul(WASM_PAGE)
}
