//! SY-17's rule: the suite compiles, and runs, against a `!Send` fixture peer.
//!
//! The peer holds the reference peer through an `Rc`, as a Durable Object holds
//! its transport, and the suite is mounted with the blocking emitter, which
//! imposes no `Send` bound anywhere. If a rule, the fixture trait or an emitter
//! grew a `Send` requirement, this file would stop compiling.

#![cfg(not(target_arch = "wasm32"))]

use std::rc::Rc;

use happenstance_core::StoreId;
use happenstance_sync::{
    Ack, EventGroup, MemoryPeerError, MemoryResume, MemorySyncPeer, PeerLimits, Pulled, PushBatch,
    SyncPeer,
};
use happenstance_sync_testkit::{
    Landed, RefusalsOf, SyncFixture, Violation, oversized_push_refusal,
};

/// A fixture whose peer is genuinely `!Send`.
#[derive(Debug)]
struct LocalFixture {
    peer: Rc<MemorySyncPeer>,
}

impl LocalFixture {
    fn new() -> Self {
        Self {
            peer: Rc::new(MemorySyncPeer::new(StoreId::from_bytes([0x5A; 16]))),
        }
    }
}

impl SyncFixture for LocalFixture {
    type Peer = LocalPeer;

    const REOPEN: happenstance_testkit::Capability = happenstance_testkit::Capability::declined(
        "the `!Send` fixture holds the reference peer in process memory behind an `Rc`, so \
         there is no medium outside the process a reopen could read back",
    );

    /// Declined: this fixture is the `!Send` mount's account of the port, and
    /// SY-32's rule is run against the reference peer's compaction by the
    /// `Send` mount, `memory_sync_conformance.rs`.
    const COMPACTION: happenstance_testkit::Capability = happenstance_testkit::Capability::declined(
        "this `!Send` mount does not drive the reference peer's compaction through its `Rc` \
         handle; SY-32's rule runs against that compaction in memory_sync_conformance.rs",
    );

    async fn connect(&self) -> Self::Peer {
        LocalPeer {
            inner: Rc::clone(&self.peer),
        }
    }

    async fn refusals(&self, peer: &Self::Peer) -> RefusalsOf<Self::Peer> {
        oversized_push_refusal(peer).await
    }

    const OVERSIZED_GROUP: happenstance_testkit::Capability =
        happenstance_testkit::Capability::SUPPORTED;

    /// Seeded into the reference peer behind the `Rc`.
    async fn land_oversized(
        &self,
        _peer: &Self::Peer,
        group: &EventGroup,
    ) -> Result<Landed, Violation> {
        // The peer keeps its own copy; the rule compares against this one.
        self.peer
            .seed(group.clone())
            .map(|()| Landed::Stored)
            .map_err(|error| Violation::new("SY-41", error.to_string()))
    }
}

/// A handle onto the shared peer, through an `Rc`.
#[derive(Debug)]
struct LocalPeer {
    inner: Rc<MemorySyncPeer>,
}

impl SyncPeer for LocalPeer {
    type Error = MemoryPeerError;
    type Resume = MemoryResume;

    async fn pull(&self, from: Option<&Self::Resume>) -> Result<Pulled<Self::Resume>, Self::Error> {
        happenstance_sync::SendSyncPeer::pull(&*self.inner, from).await
    }

    async fn push(&self, batch: &PushBatch) -> Result<Ack, Self::Error> {
        happenstance_sync::SendSyncPeer::push(&*self.inner, batch).await
    }

    fn limits(&self) -> PeerLimits {
        happenstance_sync::SendSyncPeer::limits(&*self.inner)
    }
}

/// The instantiation below only proves something if the peer is `!Send`: a
/// trait with two blanket impls, one only for `Send` types, is ambiguous
/// (`error[E0283]`) when named through a `Send` type.
const _: fn() = || {
    trait AmbiguousIfSend<Marker> {
        fn some_item() {}
    }
    impl<T: ?Sized> AmbiguousIfSend<()> for T {}
    impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}
    <LocalPeer as AmbiguousIfSend<_>>::some_item();
};

happenstance_sync_testkit::sync_peer_conformance!(
    mod_name = local_sync_conformance,
    emit = happenstance_sync_testkit::emit_sync_blocking,
    fixture = super::LocalFixture::new()
);
