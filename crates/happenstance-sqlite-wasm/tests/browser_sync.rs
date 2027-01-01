//! A log synced with another store on `wasm32-unknown-unknown`, in Node, and the
//! one rule each of the restore and watermark families has.
//!
//! `xtask/src/proof.rs` names every test here, so one that went missing fails the
//! gate.

#![cfg(target_arch = "wasm32")]

#[cfg(test)]
mod support {
    pub(crate) mod file;
    pub(crate) mod read_models;
    pub(crate) mod restore;
    pub(crate) mod round_trip;
}

use happenstance_sync_testkit::{Violation, restore_rules, watermark_rules};
use happenstance_testkit::RuleOutcome;
use support::read_models::ReadModelsFixture;
use support::restore::{AfterRestore, CopiedLog};
use wasm_bindgen_test::wasm_bindgen_test;

#[wasm_bindgen_test]
async fn a_log_syncs_and_goes_on_after_a_reload() {
    support::round_trip::a_log_syncs_and_goes_on_after_a_reload().await;
}

#[wasm_bindgen_test]
async fn restored_peer_does_not_reissue_identities() -> Result<(), Violation> {
    let outcome = restore_rules::restored_peer_does_not_reissue_identities(async || {
        CopiedLog::new(AfterRestore::Remint)
    })
    .await?;
    assert!(matches!(outcome, RuleOutcome::Ran), "{outcome:?}");
    Ok(())
}

#[wasm_bindgen_test]
async fn watermark_advances_transactionally_with_a_read_model() -> Result<(), Violation> {
    let outcome =
        watermark_rules::watermark_advances_transactionally_with_a_read_model(async || {
            ReadModelsFixture::new()
        })
        .await?;
    assert!(matches!(outcome, RuleOutcome::Ran), "{outcome:?}");
    Ok(())
}
