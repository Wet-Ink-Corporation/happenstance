//! A database restored from backup files another database wrote (#557).
//!
//! `happenstance-sync`'s own tests try every damaged byte and every wrong chain
//! over the in-memory store. This is the same code over the adapter: a file on
//! disk per export, a new database, and the two logs compared.
#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use happenstance_core::{
    AppendCondition, Event, EventId, EventStore, Query, QueryItem, ReadOptions, RecordedAt,
    SequencePosition, StoreId, collect,
};
use happenstance_sqlite::event_store::SqliteEventStore;
use happenstance_sync::backup::{BackupCheck, BackupEnd, Chain, Export, Exported, Restore};
use happenstance_sync::{IngestGroup, IngestStore, ReplicatedEvent};

/// A directory of its own for one test, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        // This binary has one test, so the process id is enough to be its own.
        let path =
            std::env::temp_dir().join(format!("happenstance-sqlite-backup-{}", std::process::id()));
        std::fs::create_dir_all(&path).expect("the directory is made");
        Self(path)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!("left {} behind: {error}", self.0.display());
        }
    }
}

fn open(path: &Path) -> SqliteEventStore {
    SqliteEventStore::open(path).expect("the database opens")
}

/// Writes an export of `store` to `path`, following `end` if there is one.
async fn export(store: &SqliteEventStore, end: Option<BackupEnd>, path: &Path) -> BackupEnd {
    let mut export = match end {
        None => Export::full(store).await,
        Some(end) => Export::following(store, end).await,
    }
    .expect("the store is the same one");
    let mut bytes = Vec::new();
    loop {
        match export.next().await.expect("the store reads") {
            Exported::Chunk(chunk) => bytes.extend(chunk),
            Exported::Done(file) => {
                std::fs::write(path, bytes).expect("the file is written");
                return file.end();
            }
        }
    }
}

/// Everything about each event but its local position.
async fn log(store: &SqliteEventStore) -> Vec<(EventId, RecordedAt, Event)> {
    collect(store.read(&Query::all(), ReadOptions::new()))
        .await
        .expect("the store reads")
        .into_iter()
        .map(|event| (event.id, event.recorded_at, event.event))
        .collect()
}

#[tokio::test]
async fn a_new_database_restored_from_two_files_holds_the_same_log() {
    let dir = TempDir::new();
    let live = open(&dir.file("live.db"));
    let opened = Event::new("Opened", &b"\x00\xff"[..]).expect("a valid type");
    // More than one page of the export and one batch of the restore.
    for _ in 0..300 {
        live.append(std::slice::from_ref(&opened), None)
            .await
            .expect("the store appends");
    }
    let weekly = dir.file("weekly.hpsb");
    let end = export(&live, None, &weekly).await;

    // Since then: a write of two, and one taken from another store.
    let joined = Event::new("Joined", &b""[..])
        .expect("a valid type")
        .with_metadata(&b"trace"[..]);
    live.append(&[joined, opened], None)
        .await
        .expect("the store appends");
    let shipped = ReplicatedEvent::new(
        EventId::new(StoreId::from_bytes([9; 16]), SequencePosition::FIRST),
        RecordedAt::from_millis(-86_400_000),
        Event::new("Shipped", &b"theirs"[..]).expect("a valid type"),
    );
    let guard = AppendCondition::new(Query::from_item(
        QueryItem::of_types(["Shipped"]).expect("a valid item"),
    ));
    let group = IngestGroup::new(std::slice::from_ref(&shipped), &[]).with_guard(Some(&guard));
    live.ingest(&[group]).await.expect("the store takes it");
    let nightly = dir.file("nightly.hpsb");
    export(&live, Some(end), &nightly).await;

    let files = [weekly, nightly].map(|path| std::fs::read(path).expect("the file is read"));
    let checked = files.each_ref().map(|bytes| {
        let mut check = BackupCheck::new();
        check.feed(bytes).expect("it is a backup");
        check.finish().expect("it is whole")
    });
    let chain = Chain::new(checked).expect("the second follows the first");

    let restored = open(&dir.file("restored.db"));
    let mut restore = Restore::new(&restored, chain.clone());
    for file in &files {
        restore.feed(file).await.expect("the store takes it");
    }
    let done = restore.finish().await.expect("the restore finishes");

    assert_eq!((done.appended, done.already_held), (303, 0));
    assert_eq!(log(&restored).await, log(&live).await);
    // The comparison also covers the guard and which events were one write.
    let mut comparison = Restore::comparing(&restored, chain);
    for file in &files {
        comparison.feed(file).await.expect("nothing differs");
    }
    let same = comparison.finish().await.expect("nothing differs");
    assert_eq!((same.already_held, same.store_goes_on), (303, false));
}
