//! Every write-group rule on `wasm32-unknown-unknown`, in Node.
//!
//! `xtask/src/proof.rs` names this target and counts its rules, so one that
//! went missing here fails the gate.

#![cfg(target_arch = "wasm32")]

#[cfg(test)]
mod support {
    pub(crate) mod file;
    pub(crate) mod log;
    pub(crate) mod sync;
}

use support::log::BrowserFixture;

happenstance_sync_testkit::write_group_store_conformance!(
    mod_name = browser_write_groups_wasm,
    emit = happenstance_sync_testkit::emit_write_group_wasm,
    fixture = super::BrowserFixture::new()
);
