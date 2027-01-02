//! What `origin_storage.test.mjs` calls in a real browser.
//!
//! Each export is one thing an application does with `OriginStorage`, and opens
//! everything afresh, as a page that was just loaded does. What is right is said
//! in the test and not here.

#![cfg(target_arch = "wasm32")]

use core::fmt;

use happenstance_core::{
    Authority, Checkpoint, Event, EventStore, ProjectionId, ProjectionStore, Query, ReadOptions,
    SequencedEvent, collect,
};
use happenstance_sqlite_wasm::{BrowserEventStore, BrowserProjectionStore, OriginStorage};
use happenstance_sync::runner::{Edge, Watermark};
use happenstance_sync::{PeerLimits, StoreSyncPeer};
use wasm_bindgen::prelude::{JsValue, wasm_bindgen};

/// The log and its read model, in one file.
const SHOP: &str = "shop.db";

/// The store the log syncs with. It is in the same storage so that it too is
/// there after a reload, and a sync that sent an event again could show it.
const HUB: &str = "hub.db";

const SOLD: ProjectionId = ProjectionId::from_static("sold");

/// Bytes that are not text, a zero among them.
const OPAQUE: &[u8] = &[0xFF, 0x00, 0xFE, 0x7B];

/// More steps than any sync here takes: one that never ends fails.
const MAX_STEPS: usize = 16;

/// A failure, as JavaScript can show it. It starts with the error's variant.
fn failure(error: impl fmt::Debug) -> JsValue {
    JsValue::from_str(&format!("{error:?}"))
}

/// Takes the storage and opens nothing.
///
/// # Errors
///
/// Why it could not be taken.
#[wasm_bindgen]
pub async fn take() -> Result<(), JsValue> {
    OriginStorage::take().await.map_err(failure)?;
    Ok(())
}

/// Appends `count` events to the log in one write.
///
/// # Errors
///
/// What the storage or the store said.
#[wasm_bindgen]
pub async fn append(count: usize) -> Result<(), JsValue> {
    let log = open(SHOP).await?;
    let events = (0..count)
        .map(|_| Event::new("Sold", OPAQUE))
        .collect::<Result<Vec<_>, _>>()
        .map_err(failure)?;
    log.append(&events, None).await.map_err(failure)?;
    Ok(())
}

/// The log's events, each as one line with all that was recorded about it.
///
/// # Errors
///
/// What the storage or the store said.
#[wasm_bindgen]
pub async fn log() -> Result<Vec<String>, JsValue> {
    listed(&open(SHOP).await?).await
}

/// The hub's events, as [`log`] lists them.
///
/// # Errors
///
/// What the storage or the store said.
#[wasm_bindgen]
pub async fn hub() -> Result<Vec<String>, JsValue> {
    listed(&open(HUB).await?).await
}

/// Counts in the read model each event its checkpoint is not past yet, and says
/// how many those were.
///
/// # Errors
///
/// What the storage or a store said.
#[wasm_bindgen]
pub async fn project() -> Result<usize, JsValue> {
    let log = open(SHOP).await?;
    let models = open_models().await?;
    models
        .with_connection(|connection| {
            connection.execute_batch(
                "CREATE TABLE IF NOT EXISTS sold (n INTEGER NOT NULL);
                 INSERT INTO sold SELECT 0 WHERE NOT EXISTS (SELECT 1 FROM sold);",
            )
        })
        .map_err(failure)?;
    let counted = match models.checkpoint(&SOLD).await.map_err(failure)? {
        Checkpoint::NeverRun => None,
        Checkpoint::Live { through } => Some(through),
        other => return Err(failure(other)),
    };

    let events = events(&log).await?;
    let mut batch = models.begin().await.map_err(failure)?;
    let mut applied = 0;
    for _ in events.iter().filter(|event| Some(event.position) > counted) {
        batch.push("UPDATE sold SET n = n + 1", []);
        applied += 1;
    }
    if let Some(last) = events.last() {
        models
            .commit(batch, &SOLD, last.position, Authority::Live)
            .await
            .map_err(failure)?;
    }
    Ok(applied)
}

/// What the read model says was sold.
///
/// # Errors
///
/// What the storage or the store said.
#[wasm_bindgen]
pub async fn sold() -> Result<u32, JsValue> {
    open_models()
        .await?
        .with_connection(|connection| {
            connection.query_row("SELECT n FROM sold", [], |row| row.get(0))
        })
        .map_err(failure)
}

/// Syncs the log with the hub from the watermark that was kept, keeps the new
/// one, and says how many events were sent.
///
/// # Errors
///
/// What the storage, a store or the sync said, or that the sync did not end.
#[wasm_bindgen]
pub async fn sync() -> Result<usize, JsValue> {
    let log = open(SHOP).await?;
    let models = open_models().await?;
    let hub = open(HUB).await?;
    let hub_id = hub.store_id().map_err(failure)?;
    // Pages smaller than the log. With one page for all of it, an edge that lost
    // its watermark would pull its own events back before it offers any, and then
    // send nothing twice (SY-27).
    let mut limits = PeerLimits::minimum();
    limits.max_batch_events = 2;
    let hub = StoreSyncPeer::with_limits(hub, open(HUB).await?, limits);

    let kept = Watermark::load(&models, hub_id).await.map_err(failure)?;
    let mut edge = kept.map_or_else(Edge::new, Edge::restored);
    let mut sent = 0;
    for _ in 0..MAX_STEPS {
        sent += edge.step(&hub, &log).await.map_err(failure)?.pushed;
        if edge.status().is_synced() {
            let watermark = edge
                .watermark()
                .ok_or_else(|| failure("synced, and no watermark"))?;
            let batch = models.begin().await.map_err(failure)?;
            watermark.commit(&models, batch).await.map_err(failure)?;
            return Ok(sent);
        }
    }
    Err(failure(edge.status()))
}

/// How many events the log holds past the watermark kept for the hub, or nothing
/// if none was kept. A watermark names the first event of the last write that was
/// synced, so this is exact after a write of one event.
///
/// # Errors
///
/// What the storage or a store said.
#[wasm_bindgen]
pub async fn unsynced() -> Result<Option<usize>, JsValue> {
    let log = open(SHOP).await?;
    let models = open_models().await?;
    let hub_id = open(HUB).await?.store_id().map_err(failure)?;
    let Some(kept) = Watermark::load(&models, hub_id).await.map_err(failure)? else {
        return Ok(None);
    };
    let past = events(&log)
        .await?
        .iter()
        .filter(|event| event.position > kept.confirmed())
        .count();
    Ok(Some(past))
}

async fn open(name: &str) -> Result<BrowserEventStore, JsValue> {
    let storage = OriginStorage::take().await.map_err(failure)?;
    storage.open(name).map_err(failure)
}

async fn open_models() -> Result<BrowserProjectionStore, JsValue> {
    let storage = OriginStorage::take().await.map_err(failure)?;
    storage.open_projections(SHOP).map_err(failure)
}

async fn events(log: &BrowserEventStore) -> Result<Vec<SequencedEvent>, JsValue> {
    collect(log.read(&Query::all(), ReadOptions::new()))
        .await
        .map_err(failure)
}

/// Sorted by identity, and without the positions: two logs that hold the same
/// events give them positions of their own.
async fn listed(log: &BrowserEventStore) -> Result<Vec<String>, JsValue> {
    let mut listed: Vec<_> = events(log)
        .await?
        .iter()
        .map(|event| format!("{} {:?} {:?}", event.id, event.recorded_at, event.event))
        .collect();
    listed.sort();
    Ok(listed)
}
