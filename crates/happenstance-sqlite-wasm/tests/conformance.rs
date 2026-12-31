//! Every event-store rule, and the generated model, on the host over a file.
//!
//! This is where the rules about closing a log and opening it again run: the
//! `wasm32` run, in `browser_conformance.rs`, has no storage that lasts.
//!
//! The concurrency family is not here. It races threads against each other, and
//! this store cannot leave the one it was made on.

#![cfg(not(target_arch = "wasm32"))]

#[cfg(test)]
mod support {
    pub(crate) mod file;
    pub(crate) mod log;
}

use support::log::BrowserFixture;

happenstance_testkit::event_store_conformance!(BrowserFixture::new());

happenstance_testkit::event_store_model_conformance!(BrowserFixture::new());
