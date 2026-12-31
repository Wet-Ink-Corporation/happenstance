//! A log carried by backup files (#557): SQLite to a file, the file into the
//! far store, and the far store's own file into a second SQLite store. Every
//! write arrives whole, with its events' identities and times and its guard.

use happenstance_sqlite::event_store::SqliteEventStore;
use happenstance_sync::backup::{BackupCheck, Chain, Export, Exported, Restore, Restored};
use happenstance_sync::{IngestStore, WriteGroupStore};

use super::groups::{grouped_log, local_groups};

/// The whole of `store`'s log as one backup file.
async fn export<S>(store: &S) -> Vec<u8>
where
    S: WriteGroupStore + IngestStore,
{
    let mut export = Export::full(store).await.expect("the store has an id");
    let mut bytes = Vec::new();
    while let Exported::Chunk(chunk) = export.next().await.expect("the store reads") {
        bytes.extend(chunk);
    }
    bytes
}

/// Restores `bytes` into `store`, or compares them with it.
async fn restore<S>(store: &S, bytes: &[u8], writes: bool) -> Restored
where
    S: WriteGroupStore + IngestStore,
{
    let mut check = BackupCheck::new();
    check.feed(bytes).expect("it is a backup");
    let chain = Chain::new([check.finish().expect("it is whole")]).expect("one full file");
    let mut restore = if writes {
        Restore::new(store, chain)
    } else {
        Restore::comparing(store, chain)
    };
    restore.feed(bytes).await.expect("the store takes it");
    restore.finish().await.expect("the restore finishes")
}

/// SQLite to `far` and back by files, `far` being empty to begin with.
pub(super) async fn sqlite_through_files<F>(far: &F)
where
    F: WriteGroupStore + IngestStore,
{
    let near = grouped_log().await;
    let written = export(&near).await;

    let landed = restore(far, &written, true).await;
    let compared = restore(far, &written, false).await;
    let back = SqliteEventStore::open_in_memory().expect("an in-memory SQLite store opens");
    restore(&back, &export(far).await, true).await;

    assert_eq!((landed.appended, landed.already_held), (8, 0));
    assert_eq!((compared.already_held, compared.store_goes_on), (8, false));
    assert_eq!(local_groups(&back).await, local_groups(&near).await);
}
