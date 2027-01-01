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

use happenstance_sync_testkit::{Violation, restore_rules, watermark_rules};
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

#[tokio::test]
async fn a_log_syncs_and_goes_on_after_a_reload() {
    support::round_trip::a_log_syncs_and_goes_on_after_a_reload().await;
}
