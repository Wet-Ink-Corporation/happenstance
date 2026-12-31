//! Every projection rule on `wasm32-unknown-unknown`, in Node.
//!
//! `xtask/src/proof.rs` names this target and counts its rules, so one that
//! went missing here fails the gate.

#![cfg(all(target_arch = "wasm32", feature = "conformance"))]

#[cfg(test)]
mod support {
    pub(crate) mod file;
    pub(crate) mod read_models;
}

use support::read_models::ReadModelsFixture;

happenstance_testkit::projection_store_conformance!(
    mod_name = browser_projections_wasm,
    emit = happenstance_testkit::emit_projection_wasm,
    fixture = ReadModelsFixture::new()
);
