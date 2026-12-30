//! What each side of an edge is handed after a device reuses an identity, and
//! what it would cost to notice (#572).
//!
//! `reused-identity <empty directory>`. See README.md.

use std::error::Error;
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures_util::TryStreamExt;
use happenstance_core::{Event, EventStore, Query, ReadOptions, SequencedEvent, Tag, Tags};
use happenstance_sqlite::event_store::SqliteEventStore;
use happenstance_sync::runner::Edge;
use happenstance_sync::{
    Ack, IngestGroup, IngestStore, PeerLimits, Pulled, PushBatch, ReplicatedEvent, StoreSyncPeer,
    SyncPeer,
};

type Failure = Box<dyn Error>;

/// Events to a call: the smallest batch limit a peer may declare.
const PAGE: usize = 128;

/// A peer that keeps what crossed the edge in each direction.
struct Spy<P> {
    inner: P,
    pulled: Mutex<Vec<ReplicatedEvent>>,
    pushed: Mutex<Vec<ReplicatedEvent>>,
}

fn keep(into: &Mutex<Vec<ReplicatedEvent>>, batch: &PushBatch) {
    into.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .extend(batch.events().cloned());
}

impl<P: SyncPeer> SyncPeer for Spy<P> {
    type Error = P::Error;
    type Resume = P::Resume;

    async fn pull(&self, from: Option<&P::Resume>) -> Result<Pulled<P::Resume>, P::Error> {
        let pulled = self.inner.pull(from).await?;
        keep(&self.pulled, &pulled.batch);
        Ok(pulled)
    }

    async fn push(&self, batch: &PushBatch) -> Result<Ack, P::Error> {
        keep(&self.pushed, batch);
        self.inner.push(batch).await
    }

    fn limits(&self) -> PeerLimits {
        self.inner.limits()
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Failure> {
    let directory = std::env::args_os()
        .nth(1)
        .ok_or("usage: reused-identity <empty directory>")?;
    let directory = Path::new(&directory);
    let mut out = std::io::stdout();
    who_is_told(directory, &mut out).await?;
    cost(directory, &mut out).await
}

/// A device synced past its backup, was put back to it, and appended again.
async fn who_is_told(directory: &Path, out: &mut impl Write) -> Result<(), Failure> {
    let (path, backup) = (directory.join("device.db"), directory.join("backup.db"));
    let hub = SqliteEventStore::open(directory.join("hub.db"))?;
    let peer = || StoreSyncPeer::new(hub.clone(), hub.clone());

    let device = SqliteEventStore::open(&path)?;
    append(&device, "Base", 1).await?;
    Edge::new().step(&peer(), &device).await?;
    let copy = backup.to_str().ok_or("the directory is not UTF-8")?;
    rusqlite::Connection::open(&path)?.execute("VACUUM INTO ?", [copy])?;
    append(&device, "LostTail", 1).await?;
    Edge::new().step(&peer(), &device).await?;
    drop(device);

    let device = SqliteEventStore::open(&backup)?;
    append(&device, "AfterRestart", 1).await?;
    append(&device, "Later", 1).await?;
    let spy = Spy {
        inner: peer(),
        pulled: Mutex::default(),
        pushed: Mutex::default(),
    };
    let mut edge = Edge::new();
    let step = edge.step(&spy, &device).await?;

    writeln!(out, "device: {}", shown(&log(&device).await?))?;
    writeln!(out, "hub:    {}", shown(&log(&hub).await?))?;
    writeln!(
        out,
        "edge synced = {}, device skipped {}, failure reported = {}",
        edge.status().is_synced(),
        step.ingested.skipped,
        edge.status().last_failure.is_some()
    )?;
    for (side, crossed, held) in [
        ("device, pulling", &spy.pulled, log(&device).await?),
        ("hub, pushed to", &spy.pushed, log(&hub).await?),
    ] {
        for offered in crossed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
        {
            if let Some(own) = held.iter().find(|own| own.id == offered.id)
                && (own.event != offered.event || own.recorded_at != offered.recorded_at)
            {
                writeln!(
                    out,
                    "{side}: offered {} while holding {} under one identity",
                    offered.event.event_type(),
                    own.event.event_type()
                )?;
            }
        }
    }
    Ok(())
}

/// Re-delivery of a log the store already holds, against reading back and
/// comparing each held row by its origin pair.
async fn cost(directory: &Path, out: &mut impl Write) -> Result<(), Failure> {
    const EVENTS: usize = 10_000;
    let path = directory.join("cost.db");
    let source = SqliteEventStore::open(directory.join("source.db"))?;
    append(&source, "Measured", EVENTS).await?;
    let events: Vec<ReplicatedEvent> = log(&source)
        .await?
        .into_iter()
        .map(|event| ReplicatedEvent::new(event.id, event.recorded_at, event.event))
        .collect();
    let store = SqliteEventStore::open(&path)?;
    ingest(&store, &events).await?;

    let reader = rusqlite::Connection::open(&path)?;
    let mut redelivered = Vec::new();
    let mut compared = Vec::new();
    for _ in 0..9 {
        let started = Instant::now();
        let skipped = ingest(&store, &events).await?;
        redelivered.push(started.elapsed());
        if skipped != EVENTS {
            return Err(format!("{skipped} of {EVENTS} skipped").into());
        }

        let started = Instant::now();
        let same = compare(&reader, &events)?;
        compared.push(started.elapsed());
        if same != EVENTS {
            return Err(format!("{same} of {EVENTS} compared equal").into());
        }
    }
    writeln!(
        out,
        "{EVENTS} held events offered again: ingest {:?}, comparing them as well {:?} more",
        median(redelivered)?,
        median(compared)?
    )?;
    Ok(())
}

/// How many of `events` match the row held under the same origin pair. The
/// tags are read but not decoded.
fn compare(reader: &rusqlite::Connection, events: &[ReplicatedEvent]) -> Result<usize, Failure> {
    let mut statement = reader.prepare(
        "SELECT event_type = ?3 AND data = ?4 AND metadata IS ?5 AND recorded_at = ?6, tags \
         FROM event WHERE origin_store = ?1 AND origin_position = ?2",
    )?;
    let mut same = 0;
    for event in events {
        let (equal, tags): (bool, Vec<u8>) = statement.query_row(
            rusqlite::params![
                event.id.store().to_bytes(),
                i64::try_from(event.id.position().get())?,
                event.event.event_type().as_str(),
                event.event.data().as_ref(),
                event.event.metadata().map(AsRef::<[u8]>::as_ref),
                event.recorded_at.as_millis(),
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        same += usize::from(equal && !tags.is_empty());
    }
    Ok(same)
}

fn median(mut times: Vec<Duration>) -> Result<Duration, Failure> {
    times.sort_unstable();
    Ok(times.get(times.len() / 2).copied().ok_or("no samples")?)
}

/// Offers `events`, and says how many the store already held.
async fn ingest(store: &SqliteEventStore, events: &[ReplicatedEvent]) -> Result<usize, Failure> {
    let mut skipped = 0;
    for page in events.chunks(PAGE) {
        let ingested = IngestStore::ingest(store, &[IngestGroup::new(page, &[])]).await?;
        skipped += ingested.skipped;
    }
    Ok(skipped)
}

/// Appends `count` events, [`PAGE`] to an append.
async fn append(store: &SqliteEventStore, kind: &str, count: usize) -> Result<(), Failure> {
    let event = Event::new(kind, vec![b'x'; 200])?
        .with_tags([Tag::new("seat:1")?].into_iter().collect::<Tags>());
    for page in vec![event; count].chunks(PAGE) {
        EventStore::append(store, page, None).await?;
    }
    Ok(())
}

async fn log(store: &SqliteEventStore) -> Result<Vec<SequencedEvent>, Failure> {
    Ok(
        EventStore::read(store, &Query::all(), ReadOptions::default())
            .try_collect()
            .await?,
    )
}

fn shown(events: &[SequencedEvent]) -> String {
    let shown: Vec<String> = events
        .iter()
        .map(|event| format!("{}@{}", event.event.event_type(), event.id.position()))
        .collect();
    shown.join("  ")
}
