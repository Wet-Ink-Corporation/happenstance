//! `NeonSyncPeer` over a restored store (#451, VT-6): the restore family
//! against the live endpoint, and its negative control.
//!
//! # How a restore is simulated
//!
//! In place, in the fixture's own schema. A backup copies, on the server, what
//! a Neon branch taken then would carry: the position sequence's state, the
//! identity row and the removal record (ADR-0110). A restore deletes every event
//! written since and puts the three back, in one transaction, as
//! `happenstance-postgres`'s `restore_family.rs` does over a connection. A real
//! branch restore was the alternative. It moves the whole database, so it would
//! take every other live test's schema with it, and it needs the project's API
//! key rather than a connection string.
//!
//! Then the documented procedure (ADR-0086, the README's *After a restore*):
//! `remint_identity`.
//!
//! # The negative control
//!
//! [`AfterRestore::NothingMore`] leaves the re-mint out, which is the mistake
//! the procedure exists to prevent, and the rule must report it.

use happenstance_core::{Event, EventStore};
use happenstance_sync_testkit::{RestoreFixture, Violation, restore_rules};
use tokio::sync::OnceCell;

use super::endpoint::{LiveTransport, fresh_schema};
use crate::config::{NeonConfig, quote_ident};
use crate::event_store::{NeonEventStore, NeonSyncPeer};
use crate::migration::qualified_removed;
use crate::transport::{IsolationLevel, SqlRequest, SqlStatement, SqlTransport};

const VT_6: &str = "VT-6";

/// What the fixture does after it has put the storage back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterRestore {
    /// The documented procedure: re-mint the identity.
    Remint,
    /// Nothing: the negative control.
    NothingMore,
}

/// One fresh schema per fixture, restorable in place.
#[derive(Debug)]
struct NeonRestoreFixture {
    /// The schema and the transport onto it, made on first use.
    schema: OnceCell<(NeonConfig, LiveTransport)>,
    after_restore: AfterRestore,
}

impl NeonRestoreFixture {
    fn new() -> Self {
        Self::with(AfterRestore::Remint)
    }

    fn with(after_restore: AfterRestore) -> Self {
        Self {
            schema: OnceCell::new(),
            after_restore,
        }
    }

    async fn schema(&self) -> &(NeonConfig, LiveTransport) {
        self.schema.get_or_init(fresh_schema).await
    }

    /// A new handle onto the fixture's schema.
    async fn store(&self) -> NeonEventStore<LiveTransport> {
        let (config, transport) = self.schema().await;
        // The store keeps both: a copy of a few names, and a handle onto the one
        // client and ledger.
        NeonEventStore::new(transport.clone(), config.clone())
    }

    /// Sends `statements` as one transaction.
    async fn arrange(&self, what: &str, statements: Vec<String>) -> Result<(), Violation> {
        let (_, transport) = self.schema().await;
        let statements = statements.into_iter().map(SqlStatement::new).collect();
        let response = transport
            .round_trip(SqlRequest::batch(statements, IsolationLevel::ReadCommitted))
            .await
            .map_err(|error| Violation::new(VT_6, format!("{what} got no answer: {error}")))?;
        if response.is_success() {
            Ok(())
        } else {
            Err(Violation::new(
                VT_6,
                format!(
                    "{what} failed (HTTP {}): {}",
                    response.status,
                    String::from_utf8_lossy(&response.body)
                ),
            ))
        }
    }
}

/// The backup's three tables, in the fixture's schema.
struct Backup {
    sequence: String,
    meta: String,
    removed: String,
}

impl Backup {
    fn of(config: &NeonConfig) -> Self {
        let table = |name: &str| format!("{}.{}", quote_ident(&config.schema), quote_ident(name));
        Self {
            sequence: table("backup_sequence"),
            meta: table("backup_meta"),
            removed: table("backup_removed"),
        }
    }
}

impl RestoreFixture for NeonRestoreFixture {
    type Peer = NeonSyncPeer<LiveTransport>;

    async fn connect(&self) -> Self::Peer {
        NeonSyncPeer::new(self.store().await)
    }

    async fn append_local(&self, events: &[Event]) -> Result<(), Violation> {
        EventStore::append(&self.store().await, events, None)
            .await
            .map(drop)
            .map_err(|error| Violation::new(VT_6, format!("a local append was refused: {error}")))
    }

    async fn back_up(&self) -> Result<(), Violation> {
        let (config, _) = self.schema().await;
        let backup = Backup::of(config);
        self.arrange(
            "taking the backup",
            vec![
                // The last backup is the one a restore goes back to.
                format!(
                    "DROP TABLE IF EXISTS {}, {}, {}",
                    backup.sequence, backup.meta, backup.removed
                ),
                format!(
                    "CREATE TABLE {} AS SELECT last_value, is_called FROM {}",
                    backup.sequence,
                    config.qualified_sequence()
                ),
                format!(
                    "CREATE TABLE {} AS SELECT * FROM {}",
                    backup.meta,
                    config.qualified_meta()
                ),
                format!(
                    "CREATE TABLE {} AS SELECT * FROM {}",
                    backup.removed,
                    qualified_removed(config)
                ),
            ],
        )
        .await
    }

    async fn restore(&self) -> Result<(), Violation> {
        let (config, _) = self.schema().await;
        let backup = Backup::of(config);
        let removed = qualified_removed(config);
        self.arrange(
            "restoring the backup",
            vec![
                format!(
                    "DELETE FROM {} WHERE position > \
                     (SELECT CASE WHEN is_called THEN last_value ELSE 0 END FROM {})",
                    config.qualified_event(),
                    backup.sequence
                ),
                format!(
                    "SELECT setval({}, last_value, is_called)::text FROM {}",
                    config.sequence_literal(),
                    backup.sequence
                ),
                format!("DELETE FROM {}", config.qualified_meta()),
                format!(
                    "INSERT INTO {} SELECT * FROM {}",
                    config.qualified_meta(),
                    backup.meta
                ),
                // After the first `DELETE`, whose trigger recorded every row it
                // took: a branch has no trigger to run, and brings the record
                // back as it was.
                format!("DELETE FROM {removed}"),
                format!("INSERT INTO {removed} SELECT * FROM {}", backup.removed),
            ],
        )
        .await?;
        match self.after_restore {
            AfterRestore::Remint => self
                .store()
                .await
                .remint_identity()
                .await
                .map(drop)
                .map_err(|error| {
                    Violation::new(VT_6, format!("the documented re-mint failed: {error}"))
                }),
            AfterRestore::NothingMore => Ok(()),
        }
    }
}

/// `happenstance_sync_testkit::emit_restore_tokio`, with this crate's
/// `#[ignore]` reason added, as every live test here carries.
macro_rules! emit_ignored_restore_tokio {
    ($($name:ident),* $(,)?) => {
        $(
            #[tokio::test]
            #[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
            async fn $name() -> ::core::result::Result<(), ::happenstance_sync_testkit::Violation> {
                ::happenstance_sync_testkit::restore_rules::$name(__restore_fixture)
                    .await?
                    .report(::core::stringify!($name));
                Ok(())
            }
        )*
    };
}
pub(crate) use emit_ignored_restore_tokio;

happenstance_sync_testkit::restore_conformance!(
    mod_name = restore_conformance,
    emit = super::emit_ignored_restore_tokio,
    fixture = super::NeonRestoreFixture::new()
);

/// The negative control: the same restore without the documented re-mint
/// reissues the identity the lost event was given, and the rule says so.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_restore_without_the_re_mint_reissues_an_identity() {
    let verdict = restore_rules::restored_peer_does_not_reissue_identities(async || {
        NeonRestoreFixture::with(AfterRestore::NothingMore)
    })
    .await;

    let violation = verdict.expect_err("a restore left un-reminted must reissue an identity");
    assert_eq!(violation.clause(), VT_6, "{violation}");
    assert!(
        violation
            .message()
            .contains("reissued an identity it had already given away"),
        "the control failed for another reason: {violation}"
    );
}
