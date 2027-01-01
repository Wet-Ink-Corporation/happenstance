//! Every suite macro takes the caller's own attributes for its tests (#717).
//!
//! `happenstance-testkit`'s test of the same name says what the form is for and
//! why every family is mounted in one file.

#![cfg(not(target_arch = "wasm32"))]

happenstance_sync_testkit::ingest_store_conformance!(
    mod_name = ingest,
    attributes = [
        #[doc = "Run with the caller's attributes."]
        #[tokio::test(flavor = "current_thread")]
    ],
    fixture = happenstance_sync_testkit::MemoryIngestFixture::new()
);

happenstance_sync_testkit::write_group_store_conformance!(
    mod_name = write_group,
    attributes = [#[tokio::test]],
    fixture = happenstance_sync_testkit::MemoryIngestFixture::new()
);

happenstance_sync_testkit::sync_peer_conformance!(
    mod_name = sync_peer,
    attributes = [#[tokio::test]],
    fixture = happenstance_sync_testkit::MemorySyncFixture::new()
);

happenstance_sync_testkit::restore_conformance!(
    mod_name = restore,
    attributes = [#[tokio::test]],
    fixture = happenstance_sync_testkit::MemoryRestoreFixture::new()
);

#[cfg(feature = "proptest")]
happenstance_sync_testkit::sync_model_conformance!(
    mod_name = sync_model,
    attributes = [#[tokio::test]],
    fixture = happenstance_sync_testkit::MemorySyncFixture::new()
);
