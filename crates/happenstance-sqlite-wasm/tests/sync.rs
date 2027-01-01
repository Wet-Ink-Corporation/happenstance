//! Every sync rule this store can run, on the host over a file.

#![cfg(not(target_arch = "wasm32"))]

#[cfg(test)]
mod support {
    pub(crate) mod file;
    pub(crate) mod log;
    pub(crate) mod read_models;
    pub(crate) mod restore;
    pub(crate) mod round_trip;
    pub(crate) mod sync;
}

use std::time::Duration;

use happenstance_sqlite_wasm::BrowserEventStore;
use happenstance_sync::{IngestError, IngestStore as _};
use happenstance_sync_testkit::{Violation, restore_rules, watermark_rules};
use support::file::TestFile;
use support::log::BrowserFixture;
use support::read_models::ReadModelsFixture;
use support::restore::{AfterRestore, CopiedLog};

happenstance_sync_testkit::ingest_store_conformance!(super::BrowserFixture::new());

happenstance_sync_testkit::write_group_store_conformance!(super::BrowserFixture::new());

happenstance_sync_testkit::restore_conformance!(super::CopiedLog::new(super::AfterRestore::Remint));

/// The control for the line above: the same copy put back, and no new identity.
#[tokio::test]
async fn a_restore_without_the_re_mint_reissues_an_identity() {
    let violation = restore_rules::restored_peer_does_not_reissue_identities(async || {
        CopiedLog::new(AfterRestore::Nothing)
    })
    .await
    .expect_err("the lost event's identity is given out again");

    assert!(
        violation
            .message()
            .contains("reissued an identity it had already given away"),
        "the control failed for another reason: {violation}"
    );
}

#[tokio::test]
async fn watermark_advances_transactionally_with_a_read_model() -> Result<(), Violation> {
    watermark_rules::watermark_advances_transactionally_with_a_read_model(async || {
        ReadModelsFixture::new()
    })
    .await?
    .report("watermark_advances_transactionally_with_a_read_model");
    Ok(())
}

/// Rejects an ingest that reports another connection's lock as the store's own
/// failure. That can also mean nobody knows what was written, and here nothing
/// was.
#[tokio::test]
async fn an_ingest_that_meets_a_lock_says_to_try_again() {
    let file = TestFile::new();
    let connection = file.connect();
    // SQLite would wait five seconds for the lock.
    connection
        .busy_timeout(Duration::ZERO)
        .expect("the timeout is set");
    let store = BrowserEventStore::new(connection).expect("the store opens");
    let other = file.connect();
    other
        .execute_batch("BEGIN IMMEDIATE")
        .expect("the other connection takes the lock");

    let met = store.ingest(&[]).await;
    assert!(matches!(met, Err(IngestError::Busy(_))), "{met:?}");

    other.execute_batch("ROLLBACK").expect("the lock is let go");
    store.ingest(&[]).await.expect("nothing is in the way now");
}

#[tokio::test]
async fn a_log_syncs_and_goes_on_after_a_reload() {
    support::round_trip::a_log_syncs_and_goes_on_after_a_reload().await;
}
