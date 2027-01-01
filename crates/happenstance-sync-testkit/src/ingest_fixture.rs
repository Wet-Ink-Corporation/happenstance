//! What a store adapter hands the ingest family, and the reference
//! implementation of it.

use alloc::format;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::future::Future;
use core::num::NonZeroUsize;

use happenstance_testkit::{Capability, Removed};

use crate::violation::{Violation, ensure};

use happenstance_core::futures_core::Stream;
use happenstance_core::{
    AppendCondition, AppendError, Event, EventId, MemoryStoreError, Query, ReadOptions,
    SendEventStore, SequencePosition, SequencedEvent, StoreId,
};
use happenstance_sync::{
    GroupPage, IngestError, IngestGroup, Ingested, MemoryIngestStore, SendIngestStore,
    SendWriteGroupStore, Watermark,
};

/// One isolated backing store that both appends and ingests, and a way to
/// reach it.
///
/// One fixture instance is one isolated backing store, and each
/// [`connect`](Self::connect) is one handle onto it: the event-store family's
/// contract, one port over. A rule calls the opener it is given for a fresh
/// instance, so no rule sees another's events.
///
/// # No `Send`, on purpose
///
/// Not `trait_variant`-derived, and bounded on the bare `EventStore` and
/// `IngestStore`, so a `!Send` store, the Durable Object's, is a valid fixture.
/// This crate's `tests/local_ingest_conformance.rs` mounts one.
///
/// # Capabilities are defaulted items
///
/// Every item past [`connect`](Self::connect) has a default, so each one
/// added is additive to every implementation written before it, as
/// `happenstance_testkit::Fixture`'s capabilities are:
///
/// * [`MID_GROUP_FAULT`](Self::MID_GROUP_FAULT) and
///   [`arm_mid_group_fault`](Self::arm_mid_group_fault), which SY-30's rule
///   needs. Declined by default, in this crate's words, and
///   [`ingest_declensions_are_stated`] rejects a fixture that keeps them.
/// * Three per-event ceilings, which SY-18's ingest rule holds to every event
///   an ingest writes. `None` by default: facts, not trades.
/// * Two per-call ceilings, [`MAX_TAGS_PER_BATCH`](Self::MAX_TAGS_PER_BATCH)
///   and [`MAX_EVENTS_PER_BATCH`](Self::MAX_EVENTS_PER_BATCH), which VT-36's
///   and VT-24's ingest rules hold to the whole call, compensation included.
///   `None` by default, for the same reason.
/// * [`REMOVAL`](Self::REMOVAL) and
///   [`remove_outside_port`](Self::remove_outside_port), which SY-40's rule
///   needs. Declined by default, and silence there misstates nothing, so
///   [`ingest_declensions_are_stated`] accepts it.
pub trait IngestFixture {
    /// The store under test: an event store that also ingests.
    type Store: happenstance_core::EventStore + happenstance_sync::IngestStore;

    /// Whether this fixture can make its store fail between two rows of one
    /// ingest group.
    ///
    /// SY-30 says a group lands whole, and a conformant store decides every
    /// refusal before it writes, so the case left is a fault inside the write.
    /// Nothing in the port reaches between two rows of one `ingest`, so the
    /// injection is the adapter's: a trigger, a constraint armed for one write.
    ///
    /// A store that can absorb every fault its fixture could arm, and commit
    /// the group anyway, declines: the rule requires an armed ingest to fail,
    /// or it has not shown that a failure leaves nothing behind.
    const MID_GROUP_FAULT: Capability = Capability::declined(UNSTATED_MID_GROUP_FAULT);

    /// The largest `data` payload, in bytes, the store accepts in one event,
    /// or `None` for no ceiling.
    ///
    /// A fact about the store rather than a trade, so an `Option` rather than
    /// a [`Capability`]. It must mirror the adapter's own constant, never a
    /// literal restated here, or the rule checks the fixture and not the store.
    const MAX_EVENT_DATA_LEN: Option<usize> = None;

    /// The most tags the store accepts on one event, or `None` for no
    /// ceiling. Mirrored, as [`MAX_EVENT_DATA_LEN`](Self::MAX_EVENT_DATA_LEN)
    /// is.
    const MAX_TAGS_PER_EVENT: Option<usize> = None;

    /// The largest `metadata`, in bytes, the store accepts on one event, or
    /// `None` for no ceiling. Mirrored, as
    /// [`MAX_EVENT_DATA_LEN`](Self::MAX_EVENT_DATA_LEN) is. Zero is a legal
    /// declaration, because the contract guarantees no metadata capacity.
    const MAX_METADATA_LEN: Option<usize> = None;

    /// The most tags, summed over every foreign event and every compensation
    /// event of one `ingest` call, the store accepts, or `None` for no ceiling
    /// beyond what its per-event ceiling and its call length already imply.
    ///
    /// Mirrored from the adapter's own constant, as
    /// [`MAX_EVENT_DATA_LEN`](Self::MAX_EVENT_DATA_LEN) is. Stating a number
    /// commits the store to landing a call that carries exactly that many and
    /// to refusing one more as `IngestError::ExceedsStoreLimit { limit:
    /// StoreLimit::TagsPerBatch, .. }`, class `Split`, with nothing written.
    /// The call is the batch: its groups and their compensation count
    /// together (VT-36, ADR-0100). It must be at least
    /// [`MAX_TAGS_PER_EVENT`](Self::MAX_TAGS_PER_EVENT), or a call of one
    /// event within its own ceiling is refused as a batch with nothing left
    /// to split.
    const MAX_TAGS_PER_BATCH: Option<usize> = None;

    /// The most events, every foreign event and every compensation event of
    /// one `ingest` call counted together, the store accepts, or `None` for no
    /// ceiling.
    ///
    /// Mirrored from the adapter's own constant, as
    /// [`MAX_EVENT_DATA_LEN`](Self::MAX_EVENT_DATA_LEN) is: on the ingest path
    /// the batch is the call (VT-24), so it is the event-store fixture's
    /// `MAX_EVENTS_PER_BATCH`, one port over. Stating a number commits the
    /// store to landing a call of exactly that many events and to refusing one
    /// more as `IngestError::ExceedsStoreLimit { limit:
    /// StoreLimit::EventsPerBatch, .. }`, class `Split`, with nothing written.
    /// It is also what VT-36's ingest rule checks a declared
    /// [`MAX_TAGS_PER_BATCH`](Self::MAX_TAGS_PER_BATCH) is reachable under.
    ///
    /// The floor is VT-24's 128, held by SY-14's bulk rule rather than by the
    /// rule that reads this, so a number below it is a legal declaration that
    /// the bulk rule fails.
    const MAX_EVENTS_PER_BATCH: Option<usize> = None;

    /// A handle onto this fixture's one backing store.
    ///
    /// An implementation in test code may panic when the environment cannot
    /// connect, as the event-store family's fixtures do: the suite has nothing
    /// to report about a store it never reached.
    fn connect(&self) -> impl Future<Output = Self::Store>;

    /// Arms the store so that its next `ingest` fails while writing the
    /// `after + 1`-th row it writes in that call.
    ///
    /// Foreign rows and compensation rows both count, in the store's own write
    /// order; a row it skips is not written and is not counted. Arming reaches
    /// handles already connected. The fault may stay armed for the fixture's
    /// life: no rule writes to an armed fixture except with the one ingest it
    /// armed for.
    ///
    /// # Errors
    ///
    /// The provided body returns a [`Violation`] of SY-30, naming the two ways
    /// to reach it: a fixture that declares
    /// [`MID_GROUP_FAULT`](Self::MID_GROUP_FAULT) supported and does not
    /// override this, or a rule that did not check the capability first. An
    /// override returns one when its environment cannot arm the fault.
    fn arm_mid_group_fault(&self, after: usize) -> impl Future<Output = Result<(), Violation>> {
        core::future::ready(Err(Violation::new(
            "SY-30",
            format!(
                "`IngestFixture::arm_mid_group_fault({after})` was called and not overridden: \
                 either this fixture declares MID_GROUP_FAULT supported and does not arm the \
                 fault, or a rule armed it without checking the capability"
            ),
        )))
    }

    /// Whether this fixture can remove events from its store outside every
    /// port, as an operator's `DELETE` would: what SY-40's rule needs to show
    /// that a removed event is not taken back.
    ///
    /// Declined by default, in [`UNSTATED_INGEST_REMOVAL`]'s words, which say
    /// the fixture has not answered and that the answer is a default. Those
    /// words are true of every fixture that says nothing, so
    /// [`ingest_declensions_are_stated`] does not hold a fixture to them, for
    /// the reason `happenstance_testkit::Fixture::REMOVAL` gives. A fixture
    /// that declares the capability and forgets
    /// [`remove_outside_port`](Self::remove_outside_port) fails the rule on
    /// every run, because the provided body answers
    /// [`Removed::Nothing`].
    const REMOVAL: Capability = Capability::declined(UNSTATED_INGEST_REMOVAL);

    /// Removes the events this store holds at `positions` outside every port
    /// (a raw `DELETE` on the adapter's own storage), and says whether it did.
    ///
    /// The contract is `happenstance_testkit::Fixture::remove_outside_port`'s,
    /// restated: every named position is one the store holds, a position named
    /// twice is removed once, and the rule names whole write groups. The
    /// removal MUST reach a handle connected before it, and MUST NOT rewind the
    /// position allocator or mint a new incarnation, because a removal that
    /// did either would be a restore, which SY-38 refuses on and SY-40 does
    /// not skip.
    ///
    /// The provided body removes nothing and answers
    /// [`Removed::Nothing`]; the rule
    /// asserts on that answer before it reads anything back.
    fn remove_outside_port(&self, positions: &[SequencePosition]) -> impl Future<Output = Removed> {
        // `let _` is load-bearing: the body uses neither argument, and the gate
        // denies `unused_variables`.
        let _ = (self, positions);
        core::future::ready(Removed::Nothing)
    }

    /// Whether this fixture can leave two appends in its store whose positions
    /// alternate, as two writers a store does not serialise can: what SY-39's
    /// interleaving rule reads back.
    ///
    /// Declined by default, in [`UNSTATED_INTERLEAVED_APPENDS`]'s words, which
    /// are true of every fixture that says nothing, so
    /// [`ingest_declensions_are_stated`] does not hold a fixture to them, for
    /// the reason [`REMOVAL`](Self::REMOVAL) gives. A store whose writers take
    /// turns declines it for good, and says so. A store whose writers do not
    /// should support it: the arrangement is the one its readers meet in
    /// production and a test meets only by luck.
    const INTERLEAVED_APPENDS: Capability = Capability::declined(UNSTATED_INTERLEAVED_APPENDS);

    /// Leaves two appends in the store whose positions alternate: `first`'s
    /// events at p1, p3, p5 and so on, `second`'s at p2, p4, p6.
    ///
    /// Each slice MUST be stored as one local append stores it, with the
    /// store's own identity and one write group named by its lowest position.
    /// How they come to alternate is the fixture's choice: two open
    /// transactions that draw positions in turn, or one raw `INSERT` that
    /// writes what they would have left. Both are committed when this returns,
    /// and a handle connected before the call reads them.
    ///
    /// The rule hands over two slices of one length, whose events carry a type
    /// and a payload and neither tags nor metadata, and checks the positions
    /// alternate before it judges the store.
    ///
    /// # Errors
    ///
    /// The provided body returns a [`Violation`] of SY-39, naming the two ways
    /// to reach it, as
    /// [`arm_mid_group_fault`](Self::arm_mid_group_fault)'s does. An override
    /// returns one when its environment cannot make the arrangement.
    fn append_interleaved(
        &self,
        first: &[Event],
        second: &[Event],
    ) -> impl Future<Output = Result<(), Violation>> {
        core::future::ready(Err(Violation::new(
            "SY-39",
            format!(
                "`IngestFixture::append_interleaved` was called with {} and {} events and not \
                 overridden: either this fixture declares INTERLEAVED_APPENDS supported and does \
                 not arrange them, or a rule called it without checking the capability",
                first.len(),
                second.len()
            ),
        )))
    }
}

/// What [`IngestFixture::INTERLEAVED_APPENDS`] says when a fixture does not.
///
/// Like [`UNSTATED_INGEST_REMOVAL`], true of every fixture that inherits it.
pub const UNSTATED_INTERLEAVED_APPENDS: &str = "this fixture has not said whether its store's writers can interleave; \
     one handle at a time never makes two appends share a range of positions, so the arrangement \
     has to come from the adapter, and this is that answer given by default rather than by its \
     author";

/// What [`IngestFixture::REMOVAL`] says when a fixture does not.
///
/// Like `happenstance_testkit::UNSTATED_REMOVAL`, its words are true of every
/// fixture that inherits them, which is why [`ingest_declensions_are_stated`]
/// does not hold a fixture to it. SY-40's rule reports a skip carrying these
/// words against every fixture that says nothing.
pub const UNSTATED_INGEST_REMOVAL: &str = "this fixture has not said whether it can remove events from its store \
     outside the port; neither `EventStore` nor `IngestStore` has a delete, so a removal has to \
     come from the adapter's own storage, and this is that answer given by default rather than \
     by its author";

/// What [`IngestFixture::MID_GROUP_FAULT`] says when a fixture says nothing.
///
/// `pub` so an adapter author can read what their silence says. A fixture
/// cannot agree with it by naming it: [`ingest_declensions_are_stated`]
/// compares the text, so the constant named is the constant inherited.
pub const UNSTATED_MID_GROUP_FAULT: &str = "this fixture cannot make its store fail between two rows of one ingest \
     group; nothing in the port reaches inside an `ingest`, so the injection has \
     to come from the adapter and this one has none to offer";

/// CF-18's machine-checked half for the ingest family: no capability `F`
/// declines carries the reason it would inherit by saying nothing.
///
/// A declined capability's reason is printed on every run as the adapter's
/// account of its own store, and a default written by this crate says the same
/// thing about every store. `happenstance_testkit::assert_declensions_are_stated`
/// is the event-store family's copy. Emitted once per mounted suite by
/// [`ingest_store_conformance!`](crate::ingest_store_conformance), not by the
/// emitter, so a third-party emitter cannot drop it. It cannot see a reason
/// that is merely bad.
///
/// The opener is taken, and never called, so `F` is inferred from the
/// macro's hoisted fixture function.
///
/// # Errors
///
/// A [`Violation`] of CF-18 naming each capability `F` declines with the
/// inherited reason.
pub fn ingest_declensions_are_stated<F: IngestFixture>(
    _opener: impl AsyncFn() -> F,
) -> Result<(), Violation> {
    let declared = [(
        "MID_GROUP_FAULT",
        F::MID_GROUP_FAULT,
        UNSTATED_MID_GROUP_FAULT,
    )];
    let unstated: Vec<&str> = declared
        .iter()
        .filter(|(_, capability, default)| capability.reason() == Some(*default))
        .map(|(name, _, _)| *name)
        .collect();
    ensure(unstated.is_empty(), "CF-18", || {
        format!(
            "this fixture declines {} without saying why: the reason printed on every run is \
             this crate's words, not the adapter's account of its store. Write the constant on \
             the `impl`, with the reason this store cannot co-operate, in your own words",
            unstated.join(", ")
        )
    })
}

/// The reference [`IngestFixture`], over [`MemoryIngestStore`].
///
/// Every ingest rule is proven against this before it is allowed to fail an
/// adapter: a rule red here is a wrong rule, not a wrong store. Each instance
/// owns one fresh store, with an incarnation of its own, and each
/// [`connect`](IngestFixture::connect) is a new handle onto it.
#[derive(Debug, Clone, Default)]
pub struct MemoryIngestFixture {
    /// Shared by every handle, so two handles see one log.
    store: Arc<MemoryIngestStore>,
}

impl MemoryIngestFixture {
    /// A fixture over a fresh in-memory store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl IngestFixture for MemoryIngestFixture {
    type Store = MemoryIngestHandle;

    /// Declined, by incapacity. The oracle's store error is uninhabited and
    /// its ingest stages every row before one `extend`, so there is no write
    /// between two rows for a fault to land in, and adding one would put a
    /// mistake switch in the reference (TST-09).
    const MID_GROUP_FAULT: Capability = Capability::declined(
        "the in-memory oracle stages every row of a call and then extends its log once, and its \
         store error cannot be constructed, so no fault can land between two rows of a group; \
         SY-30's rule is proven against the faithful wrong store and the SQLite spike instead",
    );

    /// Granted, through `MemoryIngestStore::remove`: it deletes from the one
    /// log every handle shares, records each removed identity, and leaves the
    /// allocator where it was.
    const REMOVAL: Capability = Capability::SUPPORTED;

    /// Declined, by design: one lock covers the whole of a write.
    const INTERLEAVED_APPENDS: Capability = Capability::declined(
        "the in-memory oracle holds its one lock for the whole of a write, so an append's \
         positions are always consecutive; the interleaving rule is proven against the faithful \
         wrong store instead",
    );

    fn connect(&self) -> impl Future<Output = Self::Store> {
        // Ready rather than `async`: a handle is a refcount bump, and this
        // says so where a real fixture's `connect` does I/O.
        core::future::ready(MemoryIngestHandle {
            store: Arc::clone(&self.store),
        })
    }

    fn remove_outside_port(&self, positions: &[SequencePosition]) -> impl Future<Output = Removed> {
        // The count is not the answer: a rule names only held positions, and
        // the rule reads the log back to see what went.
        let _removed: usize = self.store.remove(positions);
        core::future::ready(Removed::Deleted)
    }
}

/// One handle onto a [`MemoryIngestFixture`]'s store.
///
/// A type of its own because the orphan rule refuses `impl EventStore for
/// Arc<MemoryIngestStore>` in this crate: both the trait and `Arc` are
/// foreign, and `Arc` is not `#[fundamental]`. `Arc` because the store is
/// `Send + Sync` and the handle keeps it so, which is what lets it run under
/// the tokio emitter.
#[derive(Debug, Clone)]
pub struct MemoryIngestHandle {
    store: Arc<MemoryIngestStore>,
}

impl SendEventStore for MemoryIngestHandle {
    type Error = MemoryStoreError;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> + Send {
        SendEventStore::read(&*self.store, query, options)
    }

    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        SendEventStore::append(&*self.store, events, condition).await
    }

    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        SendEventStore::head(&*self.store).await
    }

    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        SendEventStore::contains_event_id(&*self.store, id).await
    }
}

impl SendIngestStore for MemoryIngestHandle {
    type Error = MemoryStoreError;

    async fn store_id(&self) -> Result<StoreId, Self::Error> {
        SendIngestStore::store_id(&*self.store).await
    }

    async fn ingest(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<Self::Error>> {
        SendIngestStore::ingest(&*self.store, groups).await
    }

    async fn watermark(&self) -> Result<Watermark, Self::Error> {
        SendIngestStore::watermark(&*self.store).await
    }
}

impl SendWriteGroupStore for MemoryIngestHandle {
    type Error = happenstance_sync::write_group::GroupOrderError;

    async fn read_groups(
        &self,
        after: Option<SequencePosition>,
        max_events: NonZeroUsize,
    ) -> Result<GroupPage, Self::Error> {
        SendWriteGroupStore::read_groups(&*self.store, after, max_events).await
    }
}

// Declared below the impls so their lines do not move.
impl MemoryIngestHandle {
    /// A handle onto `store`, for a fixture that swaps the store its handles
    /// reach: [`MemoryRestoreFixture`](crate::MemoryRestoreFixture)'s restore.
    pub(crate) const fn over(store: Arc<MemoryIngestStore>) -> Self {
        Self { store }
    }
}

#[cfg(test)]
mod tests {
    use core::future::Future;

    use happenstance_core::{Event, EventStore};
    use happenstance_testkit::{Capability, Removed};

    use super::{
        IngestFixture, MemoryIngestHandle, UNSTATED_INGEST_REMOVAL, ingest_declensions_are_stated,
    };
    use crate::MemoryIngestFixture;

    /// A fixture that declares nothing, so every item is the trait's default.
    struct Silent(MemoryIngestFixture);

    impl IngestFixture for Silent {
        type Store = MemoryIngestHandle;

        fn connect(&self) -> impl Future<Output = Self::Store> {
            self.0.connect()
        }
    }

    #[test]
    fn the_default_arm_reports_a_violation_of_sy_30() {
        let armed = happenstance_testkit::block_on(
            Silent(MemoryIngestFixture::new()).arm_mid_group_fault(2),
        );

        assert_eq!(armed.map_err(|violation| violation.clause()), Err("SY-30"));
    }

    /// A fixture that says nothing declines removal in this crate's words, and
    /// its removal removes nothing, so a rule that ran anyway would see it.
    #[test]
    fn a_silent_fixture_declines_removal_and_removes_nothing() {
        let silent = Silent(MemoryIngestFixture::new());

        let removed = happenstance_testkit::block_on(silent.remove_outside_port(&[]));

        assert_eq!(Silent::REMOVAL.reason(), Some(UNSTATED_INGEST_REMOVAL));
        assert_eq!(removed, Removed::Nothing);
    }

    /// Silence on removal is not a misstatement, as the event-store family's
    /// `UNSTATED_REMOVAL` is not: CF-18's check passes a fixture over it.
    #[test]
    fn the_declension_check_does_not_hold_a_fixture_to_removal() {
        assert_eq!(
            ingest_declensions_are_stated(async || States(MemoryIngestFixture::new())),
            Ok(())
        );
    }

    /// The reference grants removal, and its removal reaches a handle
    /// connected before it.
    #[test]
    fn the_reference_fixture_removes_through_a_handle_it_already_gave_out() {
        happenstance_testkit::block_on(async {
            let fixture = MemoryIngestFixture::new();
            let handle = fixture.connect().await;
            let head = handle
                .append(
                    &[Event::new("Noted", &b"a"[..]).expect("a valid event")],
                    None,
                )
                .await
                .expect("an unconditional append lands");

            let removed = fixture.remove_outside_port(&[head]).await;

            assert_eq!(MemoryIngestFixture::REMOVAL, Capability::SUPPORTED);
            assert_eq!(removed, Removed::Deleted);
            let Ok(after) = handle.head().await;
            assert_eq!(after, None, "the handle still sees the removed event");
        });
    }

    #[test]
    fn a_fixture_that_inherits_the_default_declension_is_rejected() {
        let checked = ingest_declensions_are_stated(async || Silent(MemoryIngestFixture::new()));

        assert_eq!(
            checked.map_err(|violation| violation.clause()),
            Err("CF-18")
        );
    }

    /// One that supports the fault, and one that declines it in its own words.
    struct Supports(MemoryIngestFixture);
    struct States(MemoryIngestFixture);

    impl IngestFixture for Supports {
        type Store = MemoryIngestHandle;
        const MID_GROUP_FAULT: Capability = Capability::SUPPORTED;

        fn connect(&self) -> impl Future<Output = Self::Store> {
            self.0.connect()
        }
    }

    impl IngestFixture for States {
        type Store = MemoryIngestHandle;
        const MID_GROUP_FAULT: Capability =
            Capability::declined("a test fixture over the oracle, which has no fault seam");

        fn connect(&self) -> impl Future<Output = Self::Store> {
            self.0.connect()
        }
    }

    #[test]
    fn a_supported_or_stated_capability_passes() {
        assert_eq!(
            ingest_declensions_are_stated(async || Supports(MemoryIngestFixture::new())),
            Ok(())
        );
        assert_eq!(
            ingest_declensions_are_stated(async || States(MemoryIngestFixture::new())),
            Ok(())
        );
    }
}
