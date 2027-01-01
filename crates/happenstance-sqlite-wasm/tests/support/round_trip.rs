//! A browser's log synced with another store, on both targets.

use happenstance_core::{Event, EventStore, ProjectionStore, Query, ReadOptions, SequencedEvent};
use happenstance_sqlite_wasm::{BrowserEventStore, BrowserProjectionStore};
use happenstance_sync::runner::{Edge, Watermark};
use happenstance_sync::{IngestStore, StoreSyncPeer, SyncPeer, WriteGroupStore};
use happenstance_sync_testkit::{IngestFixture, MemoryIngestFixture};

use super::file::TestFile;

/// More steps than either sync below takes: one that never ends fails.
const MAX_STEPS: usize = 16;

/// Bytes that are not text, a zero among them. They come back as they went, or
/// something on the way read them.
const OPAQUE: &[u8] = &[0xFF, 0x00, 0xFE, 0x7B];

/// The log and its read models are in one file, as an application would keep
/// them. Everything is opened again between the two syncs.
///
/// Rejects an ingest that changes an event on the way in, a read that changes it
/// on the way out, and an edge that sends the log again after a reload because
/// its watermark was not in the file.
pub(crate) async fn a_log_syncs_and_goes_on_after_a_reload() {
    let file = TestFile::new();
    let hub_fixture = MemoryIngestFixture::new();
    let hub_log = hub_fixture.connect().await;
    let hub = StoreSyncPeer::new(hub_fixture.connect().await, hub_fixture.connect().await);
    append(&hub_log, &[event("WrittenAtTheHub", OPAQUE)]).await;

    let hub_id = {
        let log = BrowserEventStore::new(file.connect()).expect("the log opens");
        let models = BrowserProjectionStore::new(file.connect()).expect("the read models open");
        append(
            &log,
            &[
                event("WrittenInTheBrowser", OPAQUE),
                event("InTheSameWrite", b""),
            ],
        )
        .await;
        append(&log, &[event("InItsOwn", b"{\"not\": \"read\"")]).await;

        let mut edge = Edge::new();
        assert_eq!(sync(&mut edge, &hub, &log).await, 3, "the browser's own");
        assert_eq!(held(&log).await, held(&hub_log).await);

        let watermark = edge.watermark().expect("the hub names itself");
        let batch = models.begin().await.expect("a batch begins");
        watermark
            .commit(&models, batch)
            .await
            .expect("the watermark is kept");
        watermark.peer()
    };

    let log = BrowserEventStore::new(file.connect()).expect("the log opens again");
    let models = BrowserProjectionStore::new(file.connect()).expect("the read models open again");
    let kept = Watermark::load(&models, hub_id)
        .await
        .expect("the watermark reads")
        .expect("it was kept");
    append(&log, &[event("AfterTheReload", OPAQUE)]).await;

    let mut edge = Edge::restored(kept);
    assert_eq!(sync(&mut edge, &hub, &log).await, 1, "only what is new");
    let events = held(&log).await;
    assert_eq!(events.len(), 5);
    assert_eq!(events, held(&hub_log).await);
}

fn event(event_type: &'static str, data: &[u8]) -> Event {
    Event::new(event_type, data.to_vec()).expect("a short type is valid")
}

async fn append<S: EventStore>(store: &S, events: &[Event]) {
    store
        .append(events, None)
        .await
        .expect("an append with no condition lands");
}

/// Steps `edge` until it is synced, and says how many events it sent.
async fn sync<P, S>(edge: &mut Edge<P::Resume>, hub: &P, log: &S) -> usize
where
    P: SyncPeer,
    S: WriteGroupStore + IngestStore,
{
    let mut pushed = 0;
    for _ in 0..MAX_STEPS {
        pushed += edge.step(hub, log).await.expect("a step succeeds").pushed;
        if edge.status().is_synced() {
            return pushed;
        }
    }
    panic!("not synced after {MAX_STEPS} steps: {:?}", edge.status());
}

/// Every event in `store`, in the order of their identities. Two logs that hold
/// the same events give them positions of their own.
async fn held<S: EventStore>(store: &S) -> Vec<(String, i64, Event)> {
    let read: Vec<SequencedEvent> =
        happenstance_core::collect(store.read(&Query::all(), ReadOptions::new()))
            .await
            .expect("the log reads");
    let mut held: Vec<_> = read
        .into_iter()
        .map(|event| {
            (
                event.id.to_string(),
                event.recorded_at.as_millis(),
                event.event,
            )
        })
        .collect();
    held.sort_by(|one, other| one.0.cmp(&other.0));
    held
}
