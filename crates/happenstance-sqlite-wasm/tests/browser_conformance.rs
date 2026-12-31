//! Every event-store rule on `wasm32-unknown-unknown`, in Node.
//!
//! `xtask/src/proof.rs` names this target and counts its rules, so one that
//! went missing here fails the gate.

#![cfg(target_arch = "wasm32")]

#[cfg(test)]
mod support {
    pub(crate) mod file;
    pub(crate) mod log;
}

use support::log::BrowserFixture;

happenstance_testkit::event_store_conformance!(
    mod_name = browser_conformance_wasm,
    emit = happenstance_testkit::emit_wasm,
    fixture = BrowserFixture::new()
);
