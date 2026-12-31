//! The Durable Object restored to a bookmark (#451, VT-6): the restore family
//! over `StoreSyncPeer<CloudflareIngestStore, CloudflareIngestStore>`, its
//! negative control, and what a missed re-mint costs a peer.
//!
//! # How a restore is simulated
//!
//! By the shim's bookmark, which `event_store/tests/remint.rs` holds to what a
//! point-in-time restore rolls back: every table, the position counter and the
//! schema. Local `workerd` implements no restore. `harness/workerd`'s
//! `deployed-remint.mjs` makes a real one, on a deployed object, when somebody
//! starts it.
//!
//! Then the documented procedure (the README's *After a point-in-time restore*):
//! `remint_identity`, before the first append.

use core::cell::RefCell;
use core::future::Future;

use happenstance_core::{Event, EventStore, SendEventStore};
use happenstance_sync::{
    IngestGroup, MemoryIngestStore, SendIngestStore, StoreSyncPeer, SyncPeer, Waiting,
};
use happenstance_sync_testkit::{RestoreFixture, Violation, restore_rules};
use wasm_bindgen_test::wasm_bindgen_test;

use super::support::{Opened, connect, local, open};
use crate::event_store::CloudflareEventStore;
use crate::event_store::ingest::CloudflareIngestStore;
use crate::host::{Bookmark, bookmark, restore_bookmark};

const VT_6: &str = "VT-6";

/// What the fixture does after it has put the storage back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterRestore {
    /// The documented procedure: re-mint the identity.
    Remint,
    /// Nothing: the negative control.
    NothingMore,
}

/// One fresh object per fixture, restorable to a bookmark.
struct ObjectRestoreFixture {
    opened: Opened,
    /// The last backup. A `RefCell` because the trait's methods take `&self`;
    /// each borrow is one statement long.
    bookmark: RefCell<Option<Bookmark>>,
    after_restore: AfterRestore,
}

impl ObjectRestoreFixture {
    fn new() -> Self {
        Self::with(AfterRestore::Remint)
    }

    fn with(after_restore: AfterRestore) -> Self {
        Self {
            opened: open(),
            bookmark: RefCell::new(None),
            after_restore,
        }
    }
}

impl RestoreFixture for ObjectRestoreFixture {
    type Peer = StoreSyncPeer<CloudflareIngestStore, CloudflareIngestStore>;

    fn connect(&self) -> impl Future<Output = Self::Peer> {
        core::future::ready(StoreSyncPeer::new(
            connect(&self.opened.host),
            connect(&self.opened.host),
        ))
    }

    async fn append_local(&self, events: &[Event]) -> Result<(), Violation> {
        EventStore::append(&connect(&self.opened.host), events, None)
            .await
            .map(drop)
            .map_err(|error| Violation::new(VT_6, format!("a local append was refused: {error}")))
    }

    fn back_up(&self) -> impl Future<Output = Result<(), Violation>> {
        self.bookmark.replace(Some(bookmark(&self.opened.sql)));
        core::future::ready(Ok(()))
    }

    async fn restore(&self) -> Result<(), Violation> {
        let mark = self
            .bookmark
            .take()
            .ok_or_else(|| Violation::new(VT_6, "the fixture restored before any backup"))?;
        restore_bookmark(&self.opened.sql, &mark);
        match self.after_restore {
            AfterRestore::Remint => CloudflareEventStore::new(self.opened.host.storage())
                .remint_identity()
                .map(drop)
                .map_err(|error| {
                    Violation::new(VT_6, format!("the documented re-mint failed: {error}"))
                }),
            AfterRestore::NothingMore => Ok(()),
        }
    }
}

/// `happenstance_sync_testkit::emit_restore_blocking` for `wasm-bindgen-test`.
/// Here and not in the testkit, because one mount does not justify a public
/// macro.
macro_rules! emit_restore_wasm {
    ($($name:ident),* $(,)?) => {
        $(
            #[::wasm_bindgen_test::wasm_bindgen_test]
            async fn $name() -> ::core::result::Result<(), ::happenstance_sync_testkit::Violation> {
                let outcome =
                    ::happenstance_sync_testkit::restore_rules::$name(__restore_fixture).await?;
                if let Some(line) = outcome.skip_line(::core::stringify!($name)) {
                    ::wasm_bindgen_test::console_log!("{}", line);
                }
                Ok(())
            }
        )*
    };
}
pub(crate) use emit_restore_wasm;

happenstance_sync_testkit::restore_conformance!(
    mod_name = restore_conformance,
    emit = super::emit_restore_wasm,
    fixture = super::ObjectRestoreFixture::new()
);

/// The negative control: the same restore without the documented re-mint
/// reissues the identity the lost event was given, and the rule says so.
#[wasm_bindgen_test]
async fn a_restore_without_the_re_mint_reissues_an_identity() {
    let verdict = restore_rules::restored_peer_does_not_reissue_identities(async || {
        ObjectRestoreFixture::with(AfterRestore::NothingMore)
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

/// What a missed re-mint costs, seen from a peer that pulled the event the
/// restore took away: the object's next event never reaches it. After the
/// re-mint it does.
#[wasm_bindgen_test]
async fn a_missed_re_mint_loses_the_next_event_at_a_peer() {
    let arrives: &[&str] = &["Lost", "WrittenAfter"];
    for (after_restore, expected) in [
        (AfterRestore::Remint, arrives),
        (AfterRestore::NothingMore, &["Lost"]),
    ] {
        let fixture = ObjectRestoreFixture::with(after_restore);
        let peer = MemoryIngestStore::new();
        fixture.back_up().await.expect("the bookmark is taken");
        write(&fixture, "Lost").await;
        pull_into(&peer, &fixture).await;

        fixture.restore().await.expect("the restore runs");
        write(&fixture, "WrittenAfter").await;
        pull_into(&peer, &fixture).await;

        let held: Vec<String> = happenstance_core::collect(SendEventStore::read(
            &peer,
            &happenstance_core::Query::all(),
            happenstance_core::ReadOptions::new(),
        ))
        .await
        .expect("the peer's log reads")
        .iter()
        .map(|event| event.event.event_type().to_string())
        .collect();
        assert_eq!(held, expected, "after {after_restore:?}");
    }
}

/// One local event of `event_type`, written to the fixture's object.
async fn write(fixture: &ObjectRestoreFixture, event_type: &str) {
    fixture
        .append_local(&[local(event_type, event_type.as_bytes(), &[])])
        .await
        .expect("a local append lands");
}

/// Pulls the object's whole log into `peer`, which one page holds.
async fn pull_into(peer: &MemoryIngestStore, fixture: &ObjectRestoreFixture) {
    let pulled = SyncPeer::pull(&fixture.connect().await, None)
        .await
        .expect("the object answers a pull");
    assert_eq!(pulled.waiting, Waiting::Nothing, "one page is the log");
    let groups: Vec<IngestGroup<'_>> = pulled
        .batch
        .groups
        .iter()
        .map(|group| IngestGroup::new(&group.events, &[]))
        .collect();
    SendIngestStore::ingest(peer, &groups)
        .await
        .expect("a peer takes what it is sent");
}
