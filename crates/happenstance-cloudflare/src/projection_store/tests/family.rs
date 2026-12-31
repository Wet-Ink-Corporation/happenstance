//! The projection conformance family, and SY-31's rule, mounted on the Durable
//! Object.
//!
//! Exhaustive by construction: the macro expands
//! `for_each_projection_store_rule!`.

use core::future::{Future, ready};

use happenstance_core::ProjectionId;
use happenstance_testkit::{Capability, ProjectionFixture, Reopened};
use wasm_bindgen_test::wasm_bindgen_test;

use super::{CloudflareProjectionStore, connect, object};
use crate::host::DurableObjectHost;
use crate::sql_storage::SqlStorage;

/// The text the armed fault raises with.
const COMMIT_FAULT_TEXT: &str = "the fixture armed a commit fault";

/// One fixture instance is one fresh Durable Object, migrated once; each
/// `connect` is one more store over it.
struct CloudflareProjectionFixture {
    /// The object, whose storage `transactionSync` lives on.
    host: DurableObjectHost,
    /// Its SQL storage, for the fault.
    sql: SqlStorage,
}

impl CloudflareProjectionFixture {
    /// A fresh object.
    fn new() -> Self {
        let (host, sql) = object();
        connect(&host).migrate().expect("the schema applies");
        Self { host, sql }
    }
}

impl ProjectionFixture for CloudflareProjectionFixture {
    type Store = CloudflareProjectionStore;

    const SECOND_HANDLE: Capability = Capability::SUPPORTED;

    /// Supported by the store's own mark, which `reset` reads inside its
    /// transaction and before any step.
    const RESET_REFUSAL: Capability = Capability::SUPPORTED;

    /// Supported by a SQLite trigger on the checkpoint table, which fires after
    /// the read model's rows are written.
    const COMMIT_FAULT: Capability = Capability::SUPPORTED;

    /// Declined here, where the object is a `node:sqlite` database in this
    /// process's memory. `harness/workerd` evicts a real object instead.
    const REOPEN: Capability = Capability::declined(
        "the shim's object is an in-memory database, so no reopen could read it back; \
         harness/workerd reads a commit back from an object it evicted",
    );

    fn connect(&self) -> impl Future<Output = Self::Store> {
        ready(connect(&self.host))
    }

    async fn reopen(&self) -> Reopened {
        Reopened::Nothing
    }

    /// Both triggers, because the checkpoint write is an upsert: which of them
    /// fires depends on whether the projection has committed before.
    fn arm_commit_fault(&self) -> impl Future<Output = ()> {
        for (name, event) in [("insert", "INSERT"), ("update", "UPDATE")] {
            self.sql
                .exec(
                    &format!(
                        "CREATE TRIGGER projection_commit_fault_{name} \
                         BEFORE {event} ON projection_checkpoint \
                         BEGIN SELECT RAISE(ABORT, '{COMMIT_FAULT_TEXT}'); END"
                    ),
                    &[],
                )
                .expect("the trigger is created");
        }
        ready(())
    }

    /// Through a fresh handle, so the mark has to reach the one the rule resets
    /// through.
    fn protect_from_reset(&self, id: &ProjectionId) -> impl Future<Output = ()> {
        connect(&self.host)
            .protect_from_reset(id)
            .expect("the mark is written");
        ready(())
    }
}

happenstance_testkit::projection_store_conformance!(
    mod_name = projection_conformance,
    emit = happenstance_testkit::emit_projection_wasm,
    fixture = CloudflareProjectionFixture::new()
);

/// SY-31: a sync watermark commits in the same transaction as a read model's
/// rows, under the reserved id.
#[wasm_bindgen_test]
async fn watermark_advances_transactionally_with_a_read_model() {
    let outcome =
        happenstance_sync_testkit::watermark_rules::watermark_advances_transactionally_with_a_read_model(
            async || CloudflareProjectionFixture::new(),
        )
        .await
        .expect("SY-31 holds");
    assert!(
        outcome.skip_line("watermark").is_none(),
        "the rule ran rather than skipping"
    );
}
