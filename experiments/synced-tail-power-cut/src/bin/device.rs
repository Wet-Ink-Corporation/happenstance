//! One device and its hub, stopped at the moment the power goes.
//!
//! `device before <arm> <device.db> <hub.db>` appends and syncs a base event,
//! waits for a line so the script can put it on the platter, appends and syncs
//! `LostTail`, then waits again with every handle open. The script images the
//! disk there: closing a connection checkpoints, which would sync the tail.
//!
//! `device after <arm> <device.db> <hub.db>` is the device on that image: it
//! appends `AfterRestart`, syncs with a fresh edge, and prints both logs.

use std::io::{BufRead, Write};
use std::path::Path;

use futures_util::TryStreamExt;
use happenstance_core::{Event, EventStore, Query, ReadOptions, SequencedEvent};
use happenstance_sqlite::event_store::SqliteEventStore;
use happenstance_sync::StoreSyncPeer;
use happenstance_sync::runner::Edge;
use synced_tail_power_cut::{Failure, open_arm};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [phase, arm, device, hub] = args.as_slice() else {
        return Err("usage: device <before|after> <arm> <device.db> <hub.db>".into());
    };
    let device = open_arm(Path::new(device), arm)?;
    let hub = SqliteEventStore::open(hub)?;
    let peer = StoreSyncPeer::new(hub.clone(), hub.clone());
    let mut edge = Edge::new();
    match phase.as_str() {
        "before" => {
            append(&device, "Base").await?;
            edge.step(&peer, &device).await?;
            wait("base")?;
            append(&device, "LostTail").await?;
            let step = edge.step(&peer, &device).await?;
            wait(&format!("LostTail pushed = {}", step.pushed))?;
        }
        "after" => {
            append(&device, "AfterRestart").await?;
            edge.step(&peer, &device).await?;
            let mut out = std::io::stdout();
            writeln!(out, "synchronous = {}", device.settings()?.synchronous())?;
            writeln!(out, "edge synced = {}", edge.status().is_synced())?;
            writeln!(out, "device: {}", log(&device).await?)?;
            writeln!(out, "hub:    {}", log(&hub).await?)?;
        }
        other => return Err(format!("unknown phase {other}").into()),
    }
    Ok(())
}

async fn append(store: &SqliteEventStore, event_type: &str) -> Result<(), Failure> {
    EventStore::append(store, &[Event::new(event_type, &b"{}"[..])?], None).await?;
    Ok(())
}

/// Says where the run has reached, then blocks until the script answers.
fn wait(reached: &str) -> Result<(), Failure> {
    let mut out = std::io::stdout();
    writeln!(out, "{reached}")?;
    out.flush()?;
    std::io::stdin().lock().read_line(&mut String::new())?;
    Ok(())
}

/// Every event's type and the origin position in its identity.
async fn log(store: &SqliteEventStore) -> Result<String, Failure> {
    let events: Vec<SequencedEvent> =
        EventStore::read(store, &Query::all(), ReadOptions::default())
            .try_collect()
            .await?;
    let shown: Vec<String> = events
        .iter()
        .map(|event| format!("{}@{}", event.event.event_type(), event.id.position()))
        .collect();
    Ok(shown.join("  "))
}
