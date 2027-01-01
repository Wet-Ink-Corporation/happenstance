//! Every suite macro takes the caller's own attributes for its tests (#717).
//!
//! An adapter that needs a live server puts `#[ignore = "..."]` on each rule.
//! That used to take a hand-copied emitter for each family. Here every family
//! is mounted in the `attributes = [...]` form, in one file, because each mount
//! defines an emitter and two with one name would not compile.
//!
//! An attribute that got lost would fail this build: `#[tokio::test]` is the
//! only thing that turns these functions into tests, and an unused function is
//! an error here.

#![cfg(not(target_arch = "wasm32"))]

use happenstance_testkit::fixtures::{MemoryFixture, MemoryProjectionFixture};

happenstance_testkit::event_store_conformance!(
    mod_name = event_store,
    attributes = [
        #[doc = "Run with the caller's attributes."]
        #[tokio::test(flavor = "current_thread")]
    ],
    fixture = MemoryFixture::new()
);

happenstance_testkit::projection_store_conformance!(
    mod_name = projection,
    attributes = [#[tokio::test]],
    fixture = MemoryProjectionFixture::new()
);

happenstance_testkit::event_store_concurrency_conformance!(
    mod_name = concurrency,
    attributes = [#[tokio::test(flavor = "multi_thread")]],
    fixture = MemoryFixture::new()
);

#[cfg(feature = "proptest")]
happenstance_testkit::event_store_model_conformance!(
    mod_name = model,
    attributes = [#[tokio::test]],
    fixture = MemoryFixture::new()
);
