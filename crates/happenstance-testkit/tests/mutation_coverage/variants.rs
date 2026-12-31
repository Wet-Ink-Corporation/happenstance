//! The **conformant** controls, and the capability instrument.
//!
//! Mutants catch under-specification: a rule that asserts too little lets a
//! wrong store through. Conformant variants catch the opposite and rarer
//! failure — **over-specification**, a rule that asserts more than the
//! specification requires, passes against `MemoryEventStore`, and fails a
//! perfectly legal adapter in the field. Nothing in the workspace catches that
//! today, which is CF-5's whole argument.
//!
//! [`GappedPositionStore`] is the first one: positions in **steps of seven from
//! 4096**. Every clause of the specification it touches permits that — positions
//! must be unique and strictly increasing, and gaps are explicitly allowed — so
//! it MUST pass every registered rule. Any rule it fails is a rule that quietly
//! assumed density or a literal starting value, and CF-6 says the *rule* is
//! wrong.
//!
//! [`PagedStreamStore`] is the second, on a different axis: its `read` stream
//! returns [`Poll::Pending`] between every item. Nothing in the specification
//! says a read stream is ready on first poll, so a rule it fails is a rule that
//! assumed a store with no network under it. It also exercises
//! `happenstance_testkit::block_on`'s parking path, which nothing else in the
//! workspace reaches.
//!
//! [`FrontierStore`] over [`Held`] is the third, and it stands where
//! `happenstance-postgres` stands: a committed row can sit above a visibility
//! frontier, so `read` does not show it while the store still holds it. Its
//! probe answers *held*, which is ES-41's reading (ADR-0095). `mutants.rs`
//! builds the same store over a probe that answers *visible*, so the pair
//! differs in one function.
//!
//! This file also holds [`DecliningFixture`], which is not a variant at all: it
//! is the instrument `capability_skips_are_reported` needs, and it is
//! deliberately absent from `for_each_mutant!`. See its documentation.

use core::cell::{Cell, RefCell};
use core::future::poll_fn;
use core::marker::PhantomData;
use core::pin::Pin;
use core::task::{Context, Poll};
use std::rc::Rc;
use std::sync::Arc;

use futures_core::Stream;
use happenstance_core::{
    AppendCondition, AppendError, ConditionViolated, Event, EventId, EventStore, EventType,
    MIN_SUPPORTED_EVENT_DATA_LEN, MIN_SUPPORTED_EVENTS_PER_BATCH, MIN_SUPPORTED_TAGS_PER_EVENT,
    MemoryProjectionStore, Query, ReadOptions, SequencePosition, SequencedEvent, StoreLimit,
};
use happenstance_testkit::fixtures::{MemoryProjectionFixture, MemoryProjectionHandle};
use happenstance_testkit::{Armed, Capability, Fixture, ProjectionFixture, Removed};

use crate::correct::{Log, LogError, LogStore, Snapshot, dense};
use crate::harness::{ProjectionSubject, Subject};

// =====================================================================
// CF-5, CF-6 — the gapped conformant variant
// =====================================================================

/// The first position a [`GappedPositionStore`] hands out.
///
/// Chosen well clear of 1 so that a rule which happens to compare against a
/// literal `1` fails loudly rather than by one.
const FIRST_GAPPED: u64 = 4096;

/// The distance between consecutive positions.
///
/// Seven rather than two, so that an off-by-one in a rule and a genuine gap
/// cannot be confused, and prime so that no position is ever a multiple of
/// another.
const GAP: u64 = 7;

/// The metadata ceiling [`GappedPositionFixture`] states and its store keeps.
///
/// The three-mutant set in `metadata_ceilings.rs` states the same number, so
/// the conformant control and the wrong stores meet the rule at one boundary.
/// ADR-0043 sets no floor, so the variant cannot sit "at the floor" here as it
/// does for the other three; the number only has to clear every metadata the
/// rest of the suite writes, the largest of which is nine bytes.
const METADATA_CEILING: usize = crate::mutants::metadata_ceilings::CEILING;

/// Allocates positions in steps of [`GAP`] starting at [`FIRST_GAPPED`].
///
/// This is a legal policy, not a defect. A real adapter reaches it by allocating
/// from a sequence with `CACHE 7`, by encoding a shard id in the low bits, or by
/// using a transaction id as the position — all three leave gaps and none of
/// them starts at 1.
fn gapped(previous: Option<SequencePosition>) -> SequencePosition {
    let raw = match previous {
        Some(previous) => previous.get().saturating_add(GAP),
        None => FIRST_GAPPED,
    };
    SequencePosition::new(raw).unwrap_or(SequencePosition::FIRST)
}

/// A completely conformant store that assigns sparse positions and survives a
/// reopen.
///
/// Two things are separated here that a naive fixture conflates. `live` is the
/// process state a reopen throws away; `committed` is the durable medium a
/// reopen restores. The durable side is a whole [`Log`] that every append is
/// decided against and every removal reaches, and each append's new rows are
/// mirrored into the appending handle's live view, so a reopen reproduces
/// the *positions*, identities and recorded times and not merely the payloads —
/// which is what `acknowledged_writes_survive_a_reopen`'s second assertion
/// checks, and the reason this variant can support `REOPEN` honestly where
/// `MemoryFixture` cannot.
///
/// # Why it restores rather than replays
///
/// It replayed `Event`s until it granted `REMOVAL` (#147). A replay
/// re-allocates, so after an interior removal it would renumber every survivor
/// above the hole, which is the store ES-38 rejects, and it re-stamps, which is
/// the shape `recorded_time_survives_a_reopen` rejects (invisible here only
/// because `correct::stamp` spends a constant). The durable side now carries
/// `SequencedEvent`s, as `tests/fixture_instruments.rs`'s `DurableFixture`
/// does, and the high-water mark with them.
///
/// # Removal
///
/// It grants `REMOVAL`, which keeps it the one fixture in the binary that
/// supports every capability but `HELD_ABOVE_FRONTIER`. The removal comes out
/// of both the live log and the durable copy, and [`Log::remove`] records the
/// highest position assigned first, so the next append lands above a removed
/// tail. That makes it the honest twin of the store ES-38's rule will reject.
///
/// It carries the **fault-injection** capability too, and that is a second axis
/// on one instrument rather than an accident. `capability_skips_are_reported`'s
/// closing assertion is that a fixture supporting everything skips nothing —
/// which catches a rule whose `require!` gate reads the wrong const, and which
/// needs one fixture that genuinely supports everything. Splitting the fault onto
/// a fourth variant would leave that assertion with nothing to run against, and
/// the two axes do not interact: the fault fires *inside* the transaction, so
/// neither the live log nor the durable record moves, and every position stays
/// where [`gapped`] put it.
#[derive(Debug, Clone)]
pub(crate) struct GappedPositionStore {
    live: Rc<RefCell<Log>>,
    committed: Rc<RefCell<Log>>,
    fault: Fault,
    /// The read path's arming, kept apart from `fault` above on purpose: a
    /// single cell would make arming a write fault arm a read one, and this
    /// variant is the control that must be wrong about nothing.
    read_fault: Fault,
}

impl EventStore for GappedPositionStore {
    type Error = LogError;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> {
        Snapshot::faulted(
            self.live
                .try_borrow()
                .map_err(|_| LogError::AlreadyBorrowed)
                .map(|log| log.select(query, options)),
            // Taken rather than read: the fault fires once, which is what
            // `Fixture::arm_read_fault` promises.
            self.read_fault.take(),
        )
    }

    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        // Fires once, and inside the transaction: whatever rows this store had
        // begun writing go back with it, so the caller's `Err` and the log agree.
        // `mutants::NoTransactionStore` is this store with the `BEGIN` removed.
        if let Some(after) = self.fault.get()
            && events.len() > after
        {
            self.fault.set(None);
            return Err(AppendError::Store(LogError::WriteFailed));
        }

        // The capacity refusal, reported through the variant VT-25 introduces
        // rather than through `Self::Error`. This is a second conformant
        // difference from `MemoryEventStore` and it is deliberate: VT-21 – VT-24
        // require every store to document a limit and to refuse beyond it
        // distinguishably.
        //
        // It precedes the write and returns before `self.committed` is touched,
        // so a refused append moves neither the live log nor the durable record
        // and `acknowledged_writes_survive_a_reopen` is untouched. The comparisons
        // are `>`, so the three guaranteed-minimum rules — which write exactly the
        // floor — are still accepted.
        if let Some(event) = events
            .iter()
            .find(|event| event.data().len() > MIN_SUPPORTED_EVENT_DATA_LEN)
        {
            return Err(AppendError::ExceedsStoreLimit {
                limit: StoreLimit::EventDataLen,
                len: event.data().len(),
            });
        }
        if let Some(event) = events
            .iter()
            .find(|event| event.tags().len() > MIN_SUPPORTED_TAGS_PER_EVENT)
        {
            return Err(AppendError::ExceedsStoreLimit {
                limit: StoreLimit::TagsPerEvent,
                len: event.tags().len(),
            });
        }
        if events.len() > MIN_SUPPORTED_EVENTS_PER_BATCH {
            return Err(AppendError::ExceedsStoreLimit {
                limit: StoreLimit::EventsPerBatch,
                len: events.len(),
            });
        }
        if let Some(metadata) = events
            .iter()
            .filter_map(Event::metadata)
            .find(|metadata| metadata.len() > METADATA_CEILING)
        {
            return Err(AppendError::ExceedsStoreLimit {
                limit: StoreLimit::MetadataLen,
                len: metadata.len(),
            });
        }

        // Decided and allocated against the durable side, which is the store,
        // and only then mirrored into this handle's live view. Both borrows are
        // taken before either log moves, so a refused borrow leaves both as
        // they were. A handle taken before a reopen therefore still writes to
        // the one store: its rows land beside the newer handles' at fresh
        // positions, rather than its stale view replacing the durable copy
        // (`a_handle_from_before_a_reopen_keeps_the_newer_handles_writes`).
        // Acknowledging before the durable side holds the rows is
        // `LosingFixture`'s defect in `tests/fixture_instruments.rs`; this
        // store is the correct sibling.
        let mut durable = self
            .committed
            .try_borrow_mut()
            .map_err(|_| AppendError::Store(LogError::AlreadyBorrowed))?;
        let mut live = self
            .live
            .try_borrow_mut()
            .map_err(|_| AppendError::Store(LogError::AlreadyBorrowed))?;
        durable.append_mirrored(&mut live, events, condition)
    }

    // Both forwarded to the correct store over the same log rather than written
    // out again: `Log`'s events are private to `correct`, and a second copy of
    // these bodies would be a second way for a *conformant control* to differ
    // from correct — which is the one thing this variant is not allowed to have.
    // Note what forwarding buys here specifically: `head_of` answers with the
    // last position *assigned*, which under [`gapped`] is 4096 + 7n and never a
    // count of events. `live` and not `committed`, because head and identity are
    // properties of what this handle can read back, and a reopen is what
    // restores one into the other.
    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        LogStore::over(&self.live).head().await
    }

    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        LogStore::over(&self.live).contains_event_id(id).await
    }
}

/// One backing store for [`GappedPositionStore`], and any number of handles onto
/// it.
#[derive(Debug)]
pub(crate) struct GappedPositionFixture {
    committed: Rc<RefCell<Log>>,
    /// Replaced wholesale by `reopen`, which is why it is a `RefCell` around the
    /// `Rc` rather than the other way round: a handle taken before the call
    /// keeps the old log, exactly as a real connection would keep talking to a
    /// closed file.
    live: RefCell<Rc<RefCell<Log>>>,
    fault: Fault,
    read_fault: Fault,
}

impl Fixture for GappedPositionFixture {
    type Store = GappedPositionStore;

    const SECOND_HANDLE: Capability = Capability::SUPPORTED;
    const REOPEN: Capability = Capability::SUPPORTED;
    const MID_BATCH_FAULT: Capability = Capability::SUPPORTED;
    // This variant is the one fixture in the binary that supports *everything*,
    // and `capability_skips_are_reported` asserts it skips nothing — so a
    // capability it declined would be a rule that never ran against a control.
    const READ_FAULT: Capability = Capability::SUPPORTED;
    // For the same reason, and because the removal reaches this store's own
    // storage: both the live log and the durable copy (#147).
    const REMOVAL: Capability = Capability::SUPPORTED;

    // CF-40. Stated at the floors rather than above them, so that this variant is
    // simultaneously the tightest legal store and a passing one: VT-21 – VT-24
    // make these numbers the minimum every store must accept, and a store that
    // accepts exactly the minimum and refuses beyond it is conformant. Choosing
    // anything larger would leave the refusal path exercised at a number no clause
    // has an opinion about.
    //
    // This is why the variant is the one that states them: it is already the
    // fixture that supports every capability, and `capability_skips_are_reported`
    // asserts it skips *nothing* — so a portfolio in which no conformant variant
    // has a ceiling is a portfolio in which
    // `append_reports_exceeded_store_limits` never runs.
    const MAX_EVENT_DATA_LEN: Option<usize> = Some(MIN_SUPPORTED_EVENT_DATA_LEN);
    const MAX_TAGS_PER_EVENT: Option<usize> = Some(MIN_SUPPORTED_TAGS_PER_EVENT);
    const MAX_EVENTS_PER_BATCH: Option<usize> = Some(MIN_SUPPORTED_EVENTS_PER_BATCH);
    // ADR-0043's metadata ceiling has no floor to state, so this one cannot be
    // "at the floor" like the three above: a ceiling of 0 would refuse the
    // eight bytes the round-trip rule writes. See [`METADATA_CEILING`].
    const MAX_METADATA_LEN: Option<usize> = Some(METADATA_CEILING);
    // And no `MAX_TAGS_PER_BATCH`, because none is legal here. At the floors
    // above, 128 events of at most 64 tags is 8,192 tags, which is VT-36's floor
    // itself, so any ceiling this store may state is one no batch can reach
    // without crossing the other two first. `UnreachableTagsPerBatchStore` is
    // the store that states one anyway.

    async fn connect(&self) -> Self::Store {
        GappedPositionStore {
            live: Rc::clone(&self.live.borrow()),
            committed: Rc::clone(&self.committed),
            fault: Rc::clone(&self.fault),
            read_fault: Rc::clone(&self.read_fault),
        }
    }

    async fn arm_mid_batch_fault(&self, after: usize) {
        self.fault.set(Some(after));
    }

    // After two items, the same arming `PagedStreamFixture` and
    // `mutants::SwallowedReadFaultFixture` use, so all three are talking about
    // the same fault: some of the read delivered, then a fetch that failed.
    async fn arm_read_fault(&self) {
        self.read_fault.set(Some(2));
    }

    async fn reopen(&self) {
        // Restored rather than replayed: see the store's "Why it restores
        // rather than replays". The copy is the new live log, and the durable
        // side keeps its own.
        let restored = self.committed.borrow().clone();
        *self.live.borrow_mut() = Rc::new(RefCell::new(restored));
    }

    // From both sides at once: the live log a held handle reads, and the
    // durable copy a reopen restores. Removing from the live side alone would
    // bring the events back at the next reopen.
    async fn remove_outside_port(&self, positions: &[SequencePosition]) -> Removed {
        let mut distinct = positions.to_vec();
        distinct.sort_unstable();
        distinct.dedup();

        let live = Rc::clone(&self.live.borrow());
        let from_live = live.borrow_mut().remove(&distinct);
        let from_durable = self.committed.borrow_mut().remove(&distinct);
        assert!(
            from_live == distinct.len() && from_durable == distinct.len(),
            "the removal names only positions this store holds, so it removes \
             {} from each side; it removed {from_live} live and {from_durable} \
             durable, so the test environment is broken",
            distinct.len()
        );
        Removed::Deleted
    }
}

impl Subject for GappedPositionFixture {
    const NAME: &'static str = "GappedPositionStore";

    fn open() -> Self {
        Self {
            committed: Rc::new(RefCell::new(Log::new(gapped))),
            live: RefCell::new(Rc::new(RefCell::new(Log::new(gapped)))),
            fault: Rc::new(Cell::new(None)),
            read_fault: Rc::new(Cell::new(None)),
        }
    }
}

/// Every position a handle reads back, in order.
fn read_positions(store: &GappedPositionStore) -> Vec<SequencePosition> {
    let query = Query::all();
    let mut stream = core::pin::pin!(store.read(&query, ReadOptions::new()));
    let mut positions = Vec::new();
    while let Some(item) =
        happenstance_testkit::block_on(poll_fn(|cx| stream.as_mut().poll_next(cx)))
    {
        positions.push(item.expect("an unarmed read yields no error").position);
    }
    positions
}

/// A handle taken before a reopen still writes to the one store.
///
/// The durable side is the store, so an append through a handle that predates
/// a reopen lands beside the writes of the handles taken after it: distinct
/// positions, both surviving the next reopen. Replacing the durable copy with
/// the appending handle's own view of the log would hand the stale handle a
/// position already taken and discard the newer handle's write.
#[test]
fn a_handle_from_before_a_reopen_keeps_the_newer_handles_writes() {
    happenstance_testkit::block_on(async {
        let fixture = GappedPositionFixture::open();
        let stale = fixture.connect().await;
        fixture.reopen().await;
        let current = fixture.connect().await;

        let newer = current
            .append(&[happenstance_testkit::fixtures::event("Newer")], None)
            .await
            .expect("an unconditional append lands");
        let older = stale
            .append(&[happenstance_testkit::fixtures::event("Older")], None)
            .await
            .expect("an unconditional append lands");
        assert_ne!(
            newer, older,
            "two acknowledged appends to one store were both given {newer}"
        );

        fixture.reopen().await;
        let mut expected = vec![newer, older];
        expected.sort_unstable();
        assert_eq!(
            read_positions(&fixture.connect().await),
            expected,
            "after the reopen, the write through the newer handle and the one \
             through the stale handle are both there"
        );
    });
}

// =====================================================================
// CF-5 — the network-shaped conformant variant
// =====================================================================

/// A stream that is never ready on first poll.
///
/// Between every item it returns [`Poll::Pending`] and wakes itself, modelling a
/// store that fetches a page at a time over a network. Nothing in the
/// specification says a read stream must be ready immediately, so a rule this
/// fails is a rule that assumed it.
///
/// It is also the only thing in the workspace that reaches
/// `happenstance_testkit::block_on`'s **parking** path. Every other harness
/// drives streams that are ready on first poll, so `block_on`'s `Poll::Pending`
/// arm — `std::thread::park` woken by the `ParkWaker` — has never executed. The
/// testkit's own machinery gets a positive control here.
#[derive(Debug)]
pub(crate) struct PagedStream {
    /// Surfaced first, like [`Snapshot`]'s, so a read failure arrives lazily.
    error: Option<LogError>,
    events: std::vec::IntoIter<SequencedEvent>,
    /// Whether the next poll is the one that fetches rather than the one that
    /// waits.
    ready: bool,
    /// How many items to yield before an armed fetch failure arrives, or `None`
    /// for "no fault armed".
    ///
    /// The **correct** answer to `Fixture::READ_FAULT`, and the reason it lives
    /// on a conformant variant rather than on a mutant: this stream and
    /// `mutants::SwallowingPagedStream` meet the same armed failure between two
    /// pages, and the only difference between them is that this one yields
    /// `Some(Err(..))` where that one yields `None`. A rule no legal store could
    /// pass would be a rule about nothing.
    fail_after: Option<usize>,
    /// Items yielded so far, which is what `fail_after` is counted against.
    yielded: usize,
}

impl PagedStream {
    /// A paging stream over `selected`, or over the failure that prevented
    /// reading it, failing after `fail_after` items if a fault is armed.
    fn new(selected: Result<Vec<SequencedEvent>, LogError>, fail_after: Option<usize>) -> Self {
        match selected {
            Ok(events) => Self {
                error: None,
                events: events.into_iter(),
                ready: false,
                fail_after,
                yielded: 0,
            },
            Err(err) => Self {
                error: Some(err),
                events: Vec::new().into_iter(),
                ready: false,
                // A read that could not start already carries an error; arming a
                // second one would make this stream wrong in two ways.
                fail_after: None,
                yielded: 0,
            },
        }
    }
}

impl Stream for PagedStream {
    type Item = Result<SequencedEvent, LogError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if !this.ready {
            this.ready = true;
            // Waking before returning `Pending` is what makes this a *slow*
            // stream rather than a hung one: `block_on` parks, the unpark token
            // is already granted, and the park returns immediately. A stream
            // that returned `Pending` without waking would hang the whole binary
            // with no message, which is the failure `catch_unwind` cannot
            // rescue.
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        this.ready = false;

        if let Some(err) = this.error.take() {
            return Poll::Ready(Some(Err(err)));
        }

        // The armed fetch failure, surfaced the way the port provides for: an
        // `Err` ITEM rather than the end of the stream. It fires once and is
        // spent, so a caller that reads again gets the whole log.
        if this.fail_after == Some(this.yielded) {
            this.fail_after = None;
            return Poll::Ready(Some(Err(LogError::ReadFailed)));
        }

        let next = this.events.next();
        if next.is_some() {
            this.yielded += 1;
        }
        Poll::Ready(next.map(Ok))
    }
}

/// A conformant store whose `read` stream yields one item per two polls.
#[derive(Debug, Clone)]
pub(crate) struct PagedStreamStore {
    log: Rc<RefCell<Log>>,
    /// Shared with the fixture and every other handle, so an arming reaches a
    /// handle a rule already holds.
    fault: Fault,
}

impl EventStore for PagedStreamStore {
    type Error = LogError;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> {
        PagedStream::new(
            self.log
                .try_borrow()
                .map_err(|_| LogError::AlreadyBorrowed)
                .map(|log| log.select(query, options)),
            // Taken rather than read: the fault fires once, which is what
            // `Fixture::arm_read_fault` promises.
            self.fault.take(),
        )
    }

    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        let mut log = self
            .log
            .try_borrow_mut()
            .map_err(|_| AppendError::Store(LogError::AlreadyBorrowed))?;
        log.append(events, condition)
    }

    // Forwarded, as [`GappedPositionStore`]'s are. Deliberately *not* made to
    // pend first: this variant's axis is stream readiness, and neither of these
    // returns a stream, so a `Poll::Pending` future here would be a second
    // difference on a control that is only allowed one.
    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        LogStore::over(&self.log).head().await
    }

    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        LogStore::over(&self.log).contains_event_id(id).await
    }
}

/// One log, and any number of paging handles onto it.
#[derive(Debug)]
pub(crate) struct PagedStreamFixture {
    log: Rc<RefCell<Log>>,
    fault: Fault,
}

impl Fixture for PagedStreamFixture {
    type Store = PagedStreamStore;

    const SECOND_HANDLE: Capability = Capability::SUPPORTED;
    // Declined honestly, and the cost is bounded: `conformant_variants_pass_everything`
    // requires every rule to have *executed* against at least one variant, and
    // `GappedPositionFixture` supports `REOPEN`, so the control is still over
    // every rule, which is the property the meta-test asserts rather than a count.
    const REOPEN: Capability = Capability::declined(
        "this variant exists for the stream-readiness axis; its log is a Vec \
         behind an Rc with no durable medium",
    );

    // Supported, and this variant is where the read-fault rule is shown to be
    // passable at all. It is `mutants::SwallowedReadFaultStore` with exactly one
    // difference: both page, both meet the same armed failure part way through,
    // and this one yields it as the `Err` item the port provides for while that
    // one answers `Poll::Ready(None)`.
    const READ_FAULT: Capability = Capability::SUPPORTED;

    async fn connect(&self) -> Self::Store {
        PagedStreamStore {
            log: Rc::clone(&self.log),
            fault: Rc::clone(&self.fault),
        }
    }

    // After two items, so that some of the read has already been delivered when
    // the failure arrives — the same arming `SwallowedReadFaultFixture` uses, so
    // the two are talking about the same fault.
    async fn arm_read_fault(&self) {
        self.fault.set(Some(2));
    }
}

impl Subject for PagedStreamFixture {
    const NAME: &'static str = "PagedStreamStore";

    fn open() -> Self {
        Self {
            log: Rc::new(RefCell::new(Log::new(dense))),
            fault: Rc::new(Cell::new(None)),
        }
    }
}

// =====================================================================
// ES-41 — a store with a frontier, and what its probe answers (ADR-0095)
// =====================================================================

/// A log whose rows can be **committed and not yet visible**.
///
/// The in-memory shape of `happenstance-postgres`'s frontier, reduced to the
/// one thing a rule can observe. Every row is held and the append condition
/// sees every row, as ES-25 requires. A read and `head` see only the rows below
/// the frontier.
///
/// The frontier is a row count rather than a predicate per row, because the
/// only way it moves is [`Fixture::arm_held_above_frontier`], and that holds
/// every later row for the rest of the fixture's life. So the visible rows are
/// always a prefix of the held ones.
///
/// A writer can also be stopped between its position and its commit (#589), by
/// [`Fixture::arm_stopped_writer`]. That lowers the frontier to beneath the
/// position it took, until it commits, and what is left is again a prefix.
#[derive(Debug, Default)]
pub(crate) struct FrontierLog {
    /// The committed rows, in position order.
    events: Vec<SequencedEvent>,
    /// How many rows, from the front, a read can see, or `None` before
    /// anything is armed, when every committed row is visible.
    frontier: Option<usize>,
    /// The last position handed out, whether or not its row has committed.
    sequence: Option<SequencePosition>,
    /// The first position of every append that has drawn and not committed.
    unfinished: Vec<SequencePosition>,
    /// The event type whose writer stops, until it is released.
    gate: Option<EventType>,
}

impl FrontierLog {
    /// Every row the store holds, visible or not.
    pub(crate) fn held(&self) -> &[SequencedEvent] {
        &self.events
    }

    /// The rows below the frontier: what a read and `head` may show.
    pub(crate) fn visible(&self) -> &[SequencedEvent] {
        let committed = self.visible_whoever_is_writing();
        let Some(oldest) = self.unfinished.iter().min() else {
            return committed;
        };
        let below = committed.partition_point(|event| event.position < *oldest);
        committed.get(..below).unwrap_or(committed)
    }

    /// [`visible`](Self::visible) without the half that waits for a writer
    /// that has a position and no row: `mutants::stopped`'s defect.
    pub(crate) fn visible_whoever_is_writing(&self) -> &[SequencedEvent] {
        self.frontier
            .and_then(|below| self.events.get(..below))
            .unwrap_or(&self.events)
    }

    /// Judges the condition over every held row and takes positions, as one
    /// step, in `correct::commit_with`'s order.
    fn draw(
        &mut self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<Vec<SequencedEvent>, AppendError<LogError>> {
        if events.is_empty() {
            return Err(AppendError::NoEvents);
        }
        if let Some(condition) = condition
            && let Some(conflict) = crate::correct::violation(&self.events, condition)
        {
            return Err(AppendError::ConditionViolated(ConditionViolated::at(
                conflict,
            )));
        }
        let drawn = crate::correct::sequence(events, self.sequence, dense);
        self.sequence = drawn.last().map(|event| event.position);
        self.unfinished
            .extend(drawn.first().map(|event| event.position));
        Ok(drawn)
    }

    /// Publishes what [`draw`](Self::draw) handed out, in position order.
    fn publish(&mut self, drawn: Vec<SequencedEvent>) {
        let first = drawn.first().map(|event| event.position);
        self.unfinished.retain(|position| Some(*position) != first);
        self.events.extend(drawn);
        self.events.sort_by_key(|event| event.position);
    }

    /// Whether a writer of `events` stands at the gate now.
    fn stops(&self, events: &[Event]) -> bool {
        self.gate
            .as_ref()
            .is_some_and(|armed| events.iter().any(|event| event.event_type() == armed))
    }
}

/// The two answers a [`FrontierStore`] may get wrong: what
/// `contains_event_id` says, which is `mutants.rs`'s mutant, and which rows a
/// read shows, which is `stopped.rs`'s. This file's conformant variant gets
/// both right.
pub(crate) trait Membership {
    /// The registry key for the store this answer is built into.
    const NAME: &'static str;

    /// Whether the store reports holding `id`.
    fn contains(log: &FrontierLog, id: EventId) -> bool;

    /// The rows a read and `head` show.
    fn visible(log: &FrontierLog) -> &[SequencedEvent] {
        log.visible()
    }
}

/// The reading ADR-0095 settles: a committed row is held, whatever the
/// frontier says.
#[derive(Debug)]
pub(crate) struct Held;

impl Membership for Held {
    const NAME: &'static str = "HeldAboveFrontierStore";

    fn contains(log: &FrontierLog, id: EventId) -> bool {
        crate::correct::contains(log.held(), id)
    }
}

/// A conformant store with a visibility frontier, generic over its probe.
#[derive(Debug)]
pub(crate) struct FrontierStore<M> {
    log: Rc<RefCell<FrontierLog>>,
    membership: PhantomData<M>,
}

impl<M: Membership> EventStore for FrontierStore<M> {
    type Error = LogError;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> {
        Snapshot::new(
            self.log
                .try_borrow()
                .map_err(|_| LogError::AlreadyBorrowed)
                .map(|log| crate::correct::select(M::visible(&log), query, options)),
        )
    }

    // Over every held row, not the visible prefix. Filtering a committed row
    // out of the condition would admit an append the consistency boundary
    // forbids, which is why a frontier store keeps the two sets apart.
    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        let drawn = self
            .log
            .try_borrow_mut()
            .map_err(|_| AppendError::Store(LogError::AlreadyBorrowed))?
            .draw(events, condition)?;
        let last = drawn
            .last()
            .map(|event| event.position)
            .ok_or(AppendError::NoEvents)?;

        // Suspends only a writer the fixture armed, so every other rule still
        // sees an append that finishes on its first poll. That is what keeps
        // `nothing_below_an_observed_position_appears_later` from opening this
        // window by polling, as it cannot on a store behind a server. The
        // waker is woken each time rather than stored: the rule's thread is
        // the only one there is.
        poll_fn(|cx| {
            if self.log.borrow().stops(events) {
                cx.waker().wake_by_ref();
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        })
        .await;

        self.log
            .try_borrow_mut()
            .map_err(|_| AppendError::Store(LogError::AlreadyBorrowed))?
            .publish(drawn);
        Ok(last)
    }

    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        let log = self
            .log
            .try_borrow()
            .map_err(|_| LogError::AlreadyBorrowed)?;
        Ok(crate::correct::head_of(M::visible(&log)))
    }

    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        let log = self
            .log
            .try_borrow()
            .map_err(|_| LogError::AlreadyBorrowed)?;
        Ok(M::contains(&log, id))
    }
}

/// One frontier log, and any number of handles onto it.
#[derive(Debug)]
pub(crate) struct FrontierFixture<M> {
    log: Rc<RefCell<FrontierLog>>,
    membership: PhantomData<M>,
}

impl<M: Membership> Fixture for FrontierFixture<M> {
    type Store = FrontierStore<M>;

    const SECOND_HANDLE: Capability = Capability::SUPPORTED;
    const REOPEN: Capability = Capability::declined(
        "this variant exists for the held-versus-visible axis; its log is a Vec \
         behind an Rc with no durable medium",
    );

    // Supported, and this pair is where the rule is shown to be passable and
    // to reject something. The two stores differ in `Membership::contains`
    // alone.
    const HELD_ABOVE_FRONTIER: Capability = Capability::SUPPORTED;

    async fn connect(&self) -> Self::Store {
        FrontierStore {
            log: Rc::clone(&self.log),
            membership: PhantomData,
        }
    }

    // Through the `Rc` every handle shares, so it reaches the handle the rule
    // connected before arming. Rows already committed stay visible, and every
    // later one is held above the frontier.
    async fn arm_held_above_frontier(&self) -> Armed {
        let mut log = self
            .log
            .try_borrow_mut()
            .expect("no borrow of the frontier log is live across arm_held_above_frontier");
        log.frontier = Some(log.events.len());
        Armed::Staged
    }

    // Supported for the same reason one rule over: `Held` passes
    // `a_stopped_writer_never_lands_beneath_an_observed_position`, and
    // `stopped::Unfenced` fails it.
    const STOPPED_WRITER: Capability = Capability::SUPPORTED;

    async fn arm_stopped_writer(&self, event_type: &EventType) -> Armed {
        self.log.borrow_mut().gate = Some(event_type.clone());
        Armed::Staged
    }

    // Nothing else draws while the rule waits, so an unfinished draw is the
    // stopped writer's.
    async fn until_a_writer_stops(&self) {
        poll_fn(|cx| {
            if self.log.borrow().unfinished.is_empty() {
                cx.waker().wake_by_ref();
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        })
        .await;
    }

    async fn release_stopped_writer(&self) {
        self.log.borrow_mut().gate = None;
    }
}

impl<M: Membership> Subject for FrontierFixture<M> {
    const NAME: &'static str = M::NAME;

    fn open() -> Self {
        Self {
            log: Rc::default(),
            membership: PhantomData,
        }
    }
}

// =====================================================================
// ES-18 — the fault-injection axis
// =====================================================================

/// How far into the next batch an armed fault fires.
///
/// A `Cell` rather than a flag on the store, because the fixture arms it and a
/// *handle* meets it: the two are different objects, and the arming has to reach
/// whichever handle the rule happens to be holding.
///
/// It lives here rather than beside either store because both ends of the axis
/// need it — [`GappedPositionStore`] rolls back when it fires and
/// `mutants::NoTransactionStore` does not — and a defect is only evidence when
/// the two differ in one thing.
pub(crate) type Fault = Rc<Cell<Option<usize>>>;

// =====================================================================
// CF-18 — the capability instrument
// =====================================================================

/// A fixture that declines **every** capability, including the one that is a
/// MUST.
///
/// # Why this is not registered in `for_each_mutant!`
///
/// It is not a mutant and it is not a variant. A mutant is a store that fails a
/// named rule; this one fails nothing — it *skips*. Registering it would make
/// `mutants_fail_exactly_their_declared_rules` assert over a store whose whole
/// content is the absence of assertions.
///
/// It exists so `capability_skips_are_reported` can check the half of CF-18 that
/// only an unco-operative fixture can show: that a capability-gated rule is
/// still **emitted and answered**, with the fixture's own reason attached,
/// rather than silently omitted.
///
/// It is also the wrong implementation that the `SECOND_HANDLE` MUST is shown to
/// reject. `two_handles_observe_each_others_appends` uses `must!` rather than
/// `require!`, so against this fixture it **fails**, quoting
/// [`SECOND_HANDLE_REASON`](Self::SECOND_HANDLE_REASON) — which is what stops
/// that assertion being one no implementation can fire.
///
/// # `connect` panics on the second call, on purpose
///
/// Declining `SECOND_HANDLE` is a claim, and a claim a rule could ignore. If a
/// capability-gated rule ran anyway — because someone deleted its `require!`
/// gate, or because `require!` stopped reading the right const — it would open a
/// second handle here and *pass quietly*, since a `LogStore` clone is perfectly
/// correct. The panic converts that silent pass into a loud
/// `Verdict::Panicked` the meta-test rejects.
#[derive(Debug)]
pub(crate) struct DecliningFixture {
    store: LogStore,
    connects: Cell<usize>,
}

impl DecliningFixture {
    /// The reason this fixture gives for declining `SECOND_HANDLE`.
    ///
    /// A `const` rather than a literal repeated in the test, because the point
    /// of the assertion is that the *fixture's own* words reach the report. Two
    /// copies of the string would let the report carry someone else's.
    pub(crate) const SECOND_HANDLE_REASON: &'static str = "this instrument declines everything so that a skip has something to be \
         reported about; it is not a conformant fixture";

    /// The reason this fixture gives for declining `REOPEN`.
    pub(crate) const REOPEN_REASON: &'static str =
        "this instrument holds a Vec behind an Rc and has no durable medium";

    /// The reason this fixture gives for declining `MID_BATCH_FAULT`.
    ///
    /// Stated rather than inherited from the trait's default, because the whole
    /// content of this fixture is that a skip carries **its own** words: a
    /// default reason reaching the report would be the testkit's, and
    /// `capability_skips_are_reported` would then be checking a string this
    /// fixture never said.
    pub(crate) const MID_BATCH_FAULT_REASON: &'static str = "this instrument declines everything, and it has no transaction to fail \
         part way through in any case";

    /// The reason this fixture gives for declining `READ_FAULT`.
    ///
    /// Stated rather than inherited, for [`MID_BATCH_FAULT_REASON`](Self::MID_BATCH_FAULT_REASON)'s
    /// reason: a default reaching the report would be the testkit's words, and
    /// `capability_skips_are_reported` would then be checking a string this
    /// fixture never said.
    pub(crate) const READ_FAULT_REASON: &'static str = "this instrument declines everything, and its read is an iterator over a \
         Vec with no fetch to fail in any case";

    /// The reason this fixture gives for declining `HELD_ABOVE_FRONTIER`.
    ///
    /// Stated rather than inherited, for
    /// [`MID_BATCH_FAULT_REASON`](Self::MID_BATCH_FAULT_REASON)'s reason.
    pub(crate) const HELD_ABOVE_FRONTIER_REASON: &'static str = "this instrument declines everything, and its store shows a row from the \
         moment it commits it, so it has no frontier to hold a row above in any case";

    /// The reason this fixture gives for declining `REMOVAL`.
    ///
    /// Stated rather than inherited, for
    /// [`MID_BATCH_FAULT_REASON`](Self::MID_BATCH_FAULT_REASON)'s reason.
    pub(crate) const REMOVAL_REASON: &'static str = "this instrument declines everything, and its store is a Vec behind an Rc \
         with no storage of its own to delete from in any case";

    /// The reason this fixture gives for declining `STOPPED_WRITER`.
    ///
    /// Stated rather than inherited, for
    /// [`MID_BATCH_FAULT_REASON`](Self::MID_BATCH_FAULT_REASON)'s reason.
    pub(crate) const STOPPED_WRITER_REASON: &'static str = "this instrument declines everything, and its append takes a position and \
         commits in one step, so there is nowhere to stop it in any case";

    /// A fresh instrument over a completely correct, densely-allocating store.
    pub(crate) fn new() -> Self {
        Self {
            store: LogStore::new(dense),
            connects: Cell::new(0),
        }
    }
}

impl Fixture for DecliningFixture {
    type Store = LogStore;

    const SECOND_HANDLE: Capability = Capability::declined(Self::SECOND_HANDLE_REASON);
    const REOPEN: Capability = Capability::declined(Self::REOPEN_REASON);
    const MID_BATCH_FAULT: Capability = Capability::declined(Self::MID_BATCH_FAULT_REASON);
    const READ_FAULT: Capability = Capability::declined(Self::READ_FAULT_REASON);
    const HELD_ABOVE_FRONTIER: Capability = Capability::declined(Self::HELD_ABOVE_FRONTIER_REASON);
    const REMOVAL: Capability = Capability::declined(Self::REMOVAL_REASON);
    const STOPPED_WRITER: Capability = Capability::declined(Self::STOPPED_WRITER_REASON);

    async fn connect(&self) -> Self::Store {
        let taken = self.connects.get() + 1;
        self.connects.set(taken);
        assert!(
            taken == 1,
            "`DecliningFixture` declines SECOND_HANDLE, so a rule that opened a \
             second handle ignored the capability gate"
        );
        self.store.clone()
    }
}

impl Subject for DecliningFixture {
    const NAME: &'static str = "DecliningFixture";

    fn open() -> Self {
        Self::new()
    }
}

// =====================================================================
// CF-18 — the projection family's declining instrument
// =====================================================================

/// A **projection** fixture that declines every capability, including the one
/// that is a MUST.
///
/// [`DecliningFixture`]'s counterpart, and it is registered nowhere for the same
/// reason: it is neither a mutant nor a conformant variant. Its store is
/// [`MemoryProjectionStore`] — correct in every respect — so the *only* thing
/// wrong with it is what it says about itself. That is what makes it an
/// instrument for CF-18 rather than a wrong store: whatever a rule does against
/// it, it did because of a declared capability and nothing else.
///
/// It is what makes the projection `SECOND_HANDLE` MUST demonstrable **today**.
/// Both baseline projection rules read the checkpoint back through a *fresh*
/// handle, so both spell `must!(F: SECOND_HANDLE)`, and against this fixture
/// both **fail**, quoting
/// [`SECOND_HANDLE_REASON`](Self::SECOND_HANDLE_REASON). Without it, CF-18's
/// projection instance would be a claim about code nothing in this binary
/// executes.
///
/// # `connect` panics on the second call, on purpose
///
/// Declining `SECOND_HANDLE` is a claim, and a claim a rule could ignore. A rule
/// that reached a second `connect()` anyway — because someone deleted its gate,
/// or because the gate stopped reading the right const — would *pass quietly*
/// here, since a second handle onto a `MemoryProjectionStore` is perfectly
/// correct. The panic converts that silent pass into a loud `Verdict::Panicked`
/// the meta-test rejects, and its message is deliberately distinguishable from
/// the gate's.
#[derive(Debug)]
pub(crate) struct DecliningProjectionFixture {
    store: Arc<MemoryProjectionStore>,
    connects: Cell<usize>,
}

impl DecliningProjectionFixture {
    /// The reason this fixture gives for declining `SECOND_HANDLE`.
    ///
    /// A `const` rather than a literal repeated in the test, for
    /// [`DecliningFixture::SECOND_HANDLE_REASON`]'s reason: the point of the
    /// assertion is that the *fixture's own* words reach the report, and two
    /// copies of the string would let the report carry someone else's.
    pub(crate) const SECOND_HANDLE_REASON: &'static str = "this instrument declines everything so that a declension has something \
         to be reported about; it is not a conformant fixture";

    /// The reason this fixture gives for declining `RESET_REFUSAL`.
    pub(crate) const RESET_REFUSAL_REASON: &'static str = "this instrument declines everything, and the store under it has no \
         protection policy to refuse a reset with in any case";

    /// The reason this fixture gives for declining `COMMIT_FAULT`.
    pub(crate) const COMMIT_FAULT_REASON: &'static str = "this instrument declines everything, and the store under it applies both \
         halves of a commit under one lock, so it has no write that could be \
         made to fail in any case";

    /// The reason this fixture gives for declining `REOPEN`.
    pub(crate) const REOPEN_REASON: &'static str = "this instrument declines everything, and the store under it keeps its \
         rows and checkpoints in process memory alone, so there is no medium a \
         reopen could read them back from in any case";

    /// A fresh instrument over a completely correct projection store.
    pub(crate) fn new() -> Self {
        Self {
            store: Arc::new(MemoryProjectionStore::new()),
            connects: Cell::new(0),
        }
    }
}

impl ProjectionFixture for DecliningProjectionFixture {
    type Store = MemoryProjectionHandle;

    const SECOND_HANDLE: Capability = Capability::declined(Self::SECOND_HANDLE_REASON);
    const RESET_REFUSAL: Capability = Capability::declined(Self::RESET_REFUSAL_REASON);
    const REOPEN: Capability = Capability::declined(Self::REOPEN_REASON);
    const COMMIT_FAULT: Capability = Capability::declined(Self::COMMIT_FAULT_REASON);

    async fn connect(&self) -> Self::Store {
        let taken = self.connects.get() + 1;
        self.connects.set(taken);
        assert!(
            taken == 1,
            "`DecliningProjectionFixture` declines SECOND_HANDLE, so a rule that \
             opened a second handle ignored the capability gate"
        );
        MemoryProjectionHandle::new(Arc::clone(&self.store))
    }
}

impl ProjectionSubject for DecliningProjectionFixture {
    const NAME: &'static str = "DecliningProjectionFixture";

    fn open() -> Self {
        Self::new()
    }
}

/// The mirror instrument: the reference projection fixture, driven through the
/// same enumeration.
///
/// It supports `SECOND_HANDLE`, which every rule in the family needs, so a skip
/// against it can only ever be one of the capabilities it honestly declines —
/// anything else means a gate reads the wrong const.
///
/// It declines two, for reasons that are the store's rather than the fixture's.
/// `RESET_REFUSAL`, because `MemoryProjectionStore` has no protection policy to
/// refuse a reset with. And `COMMIT_FAULT`, because that store applies both
/// halves of a commit under one write lock and has no write that can be made to
/// fail. **Both are now read by a rule** — `refused_reset_changes_nothing` and
/// `failed_commit_leaves_both_unchanged` respectively — so this fixture reports
/// exactly two skips, and `assert_reference_projection_declensions` pins that
/// set by name and checks each skip's capability and stated reason.
impl ProjectionSubject for MemoryProjectionFixture {
    const NAME: &'static str = "MemoryProjectionFixture";

    fn open() -> Self {
        Self::new()
    }
}

// The trailing model's instruments: a store whose reads trail its commits,
// three conformant controls, four wrong twins, one stalled store, and the
// wrapper that measures the weakening.
// Declared here, at the end, so that no line above moves, and from this module
// for `mutants::metadata_ceilings`'s reason: a file loaded through `#[path]`
// owns its directory, so this resolves to `mutation_coverage/trailing.rs`. Behind
// `proptest` because the model family is, and nothing else drives them.
#[cfg(feature = "proptest")]
pub(crate) mod trailing;

// CF-42's instrument: any registered fixture behind a lag that only its
// fixture's `settle_frontier` ends, and the meta-tests that measure the
// read-back rules against it. Declared here for `trailing`'s reason, and not
// feature-gated, because the rules it drives are not.
pub(crate) mod lagging;
