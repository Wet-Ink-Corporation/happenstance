//! An in-memory [`SyncPeer`](crate::SyncPeer), behind the `memory` feature.
//!
//! It is a *peer*, not a store: it holds whatever was pushed to it and hands it
//! back on pull. Two of them wired to each other is the smallest thing that
//! exercises a runner.
//!
//! # Why it exists: three jobs, one type
//!
//! The same three `happenstance-core` gives for `MemoryEventStore`, one port
//! over, and the same cold start the projection port had without one:
//!
//! 1. **The oracle.** `happenstance-sync-testkit`'s suite is pointed at this
//!    peer first (its `memory_sync_conformance` test): the reference peer every
//!    conformance rule must pass against before it may fail a real adapter. A
//!    rule red here is a wrong rule, not a wrong peer. So the bodies are real — a fixture
//!    whose methods are `todo!()` cannot be the thing a suite is pointed at —
//!    and that is the difference between this type and the two stand-ins in
//!    this crate's `tests/`.
//! 2. **The doctest target.** Every example in this crate that needs a peer
//!    uses this one, so the examples run rather than merely compile.
//! 3. **Something to test against.** An application author can write and test
//!    their sync wiring before a real peer exists, as [`MemorySyncPeer`]'s
//!    example shows.
//!
//! # Behind a feature, and not a default
//!
//! A deployment never replicates to a peer that lives in its own memory, so the
//! type is off unless asked for: `features = ["memory"]`, normally in
//! `[dev-dependencies]`.

use alloc::collections::BTreeSet;
use alloc::vec::Vec;

use std::sync::{Mutex, PoisonError};

use happenstance_core::{EventId, StoreId};

use crate::identity::{ReplicatedEvent, Watermark};
use crate::peer::{
    Ack, EventGroup, PeerLimits, PullBatchLimit, Pulled, PushBatch, SendSyncPeer, Waiting,
};

/// Where a [`MemorySyncPeer`] pull left off.
///
/// An owned index, not a borrow into the peer and not an iterator held inside
/// it. Dropping the peer and rebuilding it from the same backing log leaves this
/// token valid, which is the property the port requires and the property an
/// in-memory cursor would quietly fail to have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct MemoryResume {
    next_group: usize,
}

impl MemoryResume {
    /// The token that starts from the beginning of the far side's log.
    #[must_use]
    pub const fn start() -> Self {
        Self { next_group: 0 }
    }

    /// How many groups this token has already consumed.
    #[must_use]
    pub const fn consumed(self) -> usize {
        self.next_group
    }
}

/// How [`MemorySyncPeer`] fails.
///
/// Short, because an in-memory peer has almost no transport to fail. Each
/// variant here is real: a poisoned lock, a push over the limits this peer
/// declared, and a pull from below what its compaction forgot.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MemoryPeerError {
    /// A previous holder of the lock panicked, so the log may be torn.
    ///
    /// `std::sync::PoisonError` borrows the guard it came from, so it cannot be
    /// carried in an owned error. Flattening it loses nothing here: there is no
    /// recovery path for a torn in-memory log.
    #[error("the peer's log lock was poisoned by a panic in another thread")]
    Poisoned,

    /// The pushed batch exceeds the limits [`PeerLimits`] declared.
    ///
    /// Present so that a runner which ignores `limits()` still gets a
    /// distinguishable failure rather than a truncated log. Retrying the same
    /// batch will fail identically; it has to be split.
    #[error("push of {actual} bytes exceeds this peer's declared limit of {limit}")]
    BatchTooLarge {
        /// What was offered.
        actual: usize,
        /// What this peer declared it could take.
        limit: usize,
    },

    /// The pull's token has not reached the newest event this peer's
    /// compaction forgot, so the history between them is gone (SY-32).
    ///
    /// Class [`Reseed`](crate::FailureClass::Reseed): a retry fails the same
    /// way for ever. The refused token is handed back.
    #[error(
        "{} reaches below this peer's retention floor at {floor}: the history between has been forgotten",
        PullFrom(.from.as_ref())
    )]
    BelowRetentionFloor {
        /// The newest event compaction dropped, as
        /// [`PeerLimits::retention_floor`] reports it.
        floor: EventId,
        /// The token that was refused. `None` is a pull from the start.
        from: Option<MemoryResume>,
    },
}

/// Where a refused pull started, for [`MemoryPeerError::BelowRetentionFloor`]'s
/// message.
struct PullFrom<'a>(Option<&'a MemoryResume>);

impl core::fmt::Display for PullFrom<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self.0 {
            None => f.write_str("a pull from the start"),
            Some(from) => write!(f, "a pull after {} groups", from.consumed()),
        }
    }
}

/// An in-memory peer.
///
/// `Send + Sync`, so it implements [`SendSyncPeer`] and gets the bare
/// [`SyncPeer`](crate::SyncPeer) for free. That is the right choice for a
/// fixture: a suite written against it can be run under `tokio::spawn`, and the
/// `!Send` half of the port is exercised by the Durable-Object-shaped stand-in
/// in `tests/` instead.
///
/// `Mutex` rather than `RefCell` for exactly that reason, and the cost is
/// stated rather than hidden: every method can now fail with
/// [`MemoryPeerError::Poisoned`], a failure mode a single-threaded peer does not
/// have.
///
/// # Examples
///
/// A device pushes what it holds to a hub, and a second device pulls it — the
/// hub-and-spoke shape, with the hub played by this type:
///
/// ```
/// use happenstance_core::{Event, EventId, RecordedAt, SequencePosition, StoreId};
/// use happenstance_sync::{
///     EventGroup, MemorySyncPeer, PushBatch, ReplicatedEvent, SyncPeer,
/// };
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), Box<dyn core::error::Error>> {
/// let tablet = StoreId::from_bytes([1; 16]);
/// let hub = MemorySyncPeer::new(StoreId::from_bytes([2; 16]));
///
/// // An event the tablet already made durable, carrying the identity it minted.
/// let recorded = ReplicatedEvent::new(
///     EventId::new(tablet, SequencePosition::FIRST),
///     RecordedAt::from_millis(1_700_000_000_000),
///     Event::new("ReadingTaken", &b"{\"celsius\":4}"[..])?,
/// );
/// let batch = PushBatch::new(vec![EventGroup::new(None, vec![recorded])]);
///
/// // The hub takes it once; offering it again is a skip, never a second copy.
/// let first = hub.push(&batch).await?;
/// assert_eq!((first.appended, first.skipped), (1, 0));
/// let again = hub.push(&batch).await?;
/// assert_eq!((again.appended, again.skipped), (0, 1));
/// assert_eq!(again.confirmed.get(tablet), Some(SequencePosition::FIRST));
///
/// // Another device pulls from the start and gets it, with an owned token
/// // that survives this handle being dropped.
/// let pulled = hub.pull(None).await?;
/// assert_eq!(pulled.batch.events().count(), 1);
/// let caught_up = hub.pull(Some(&pulled.resume)).await?;
/// assert_eq!(caught_up.batch.events().count(), 0, "empty means caught up");
/// assert_eq!(caught_up.waiting, happenstance_sync::Waiting::Nothing);
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct MemorySyncPeer {
    store: StoreId,
    limits: PeerLimits,
    state: Mutex<PeerState>,
}

#[derive(Debug, Default)]
struct PeerState {
    groups: Vec<EventGroup>,
    /// What [`Ack::confirmed`] reports: the highest position held per origin.
    /// A high-water mark, so it is **not** what dedupe consults — see `held`.
    seen: Watermark,
    /// Every identity this peer holds, which is what dedupe consults (SY-11).
    ///
    /// Exact membership, not the watermark above. A page held in flight can
    /// land after a later one, so an origin's lower position can arrive after
    /// its higher one; a peer that dedupes by "at or below the highest position
    /// seen" calls that event held and drops it, and nothing downstream ever
    /// sees it. The sync testkit's model family found this in this peer.
    held: BTreeSet<EventId>,
    /// What compaction has dropped from the front of `groups`, if anything
    /// (SY-32). `compact.rs` says how it is kept.
    compaction: Option<Compaction>,
}

impl MemorySyncPeer {
    /// A peer with the minimum conformant limits.
    ///
    /// `store` has to be unique among the stores it exchanges events with,
    /// because duplicates are recognised by it. One taken from
    /// `MemoryEventStore::new()` is not unique on `wasm32-unknown-unknown`.
    #[must_use]
    pub fn new(store: StoreId) -> Self {
        Self::with_limits(store, PeerLimits::minimum())
    }

    /// A peer that declares `limits`.
    ///
    /// Useful for the case the port exists to make survivable: an origin that
    /// has already durably committed an event larger than the far side can
    /// represent.
    ///
    /// `limits.retention_floor` is not reported: the floor this peer's own
    /// [compaction](Self::compact_recorded_before) sets replaces it, `None`
    /// until then. A floor a peer declares and does not enforce is the silent
    /// failure SY-32 forbids.
    #[must_use]
    pub fn with_limits(store: StoreId, limits: PeerLimits) -> Self {
        Self {
            store,
            limits,
            state: Mutex::new(PeerState::default()),
        }
    }

    /// The store incarnation this peer speaks for.
    #[must_use]
    pub const fn store_id(&self) -> StoreId {
        self.store
    }

    /// Seeds the peer's log directly, without going through a push.
    ///
    /// For building a fixture's starting state. Skips the limit checks on
    /// purpose: a test that needs an oversized event on the far side has to be
    /// able to put one there.
    ///
    /// # Errors
    ///
    /// [`MemoryPeerError::Poisoned`] if the log lock was poisoned.
    pub fn seed(&self, group: EventGroup) -> Result<(), MemoryPeerError> {
        let mut state = self.state.lock().map_err(|_| MemoryPeerError::Poisoned)?;
        for event in &group.events {
            state.seen.advance(event.id.store(), event.id.position());
            state.held.insert(event.id);
        }
        state.groups.push(group);
        Ok(())
    }

    /// How many groups this peer holds.
    ///
    /// # Errors
    ///
    /// [`MemoryPeerError::Poisoned`] if the log lock was poisoned.
    pub fn group_count(&self) -> Result<usize, MemoryPeerError> {
        let state = self.state.lock().map_err(|_| MemoryPeerError::Poisoned)?;
        Ok(state.groups.len())
    }
}

impl SendSyncPeer for MemorySyncPeer {
    type Error = MemoryPeerError;
    type Resume = MemoryResume;

    async fn pull(&self, from: Option<&Self::Resume>) -> Result<Pulled<Self::Resume>, Self::Error> {
        let state = self.state.lock().map_err(|_| MemoryPeerError::Poisoned)?;
        // A token counts groups from the start of the log as it was ever
        // written; `next` counts them in what compaction left (SY-32). A pull
        // from the start of a compacted log is refused like a stale token:
        // `floor_token` is the explicit way to accept the gap.
        let dropped = Compaction::dropped(state.compaction);
        let wanted = from.map_or(0, |from| from.next_group);
        let mut next = Compaction::locate(state.compaction, wanted).map_err(|floor| {
            MemoryPeerError::BelowRetentionFloor {
                floor,
                from: from.copied(),
            }
        })?;
        let mut budget = PullBatchLimit::from(&self.limits);
        let mut groups = Vec::new();

        // One round trip's worth and no more: the loop stops at the first group
        // that does not fit rather than truncating one, because a half-delivered
        // group is the one thing `EventGroup` exists to prevent. A group that
        // fits no budget goes when it is first, and alone (SY-41).
        while let Some(group) = state.groups.get(next) {
            let fits = budget.admits(group);
            if !fits && !groups.is_empty() {
                break;
            }
            budget.charge(group);
            groups.push(group.clone());
            next += 1;
            if !fits {
                break;
            }
        }

        // Counted under the guard the fill loop held, so the count describes
        // exactly what lies past the token returned (SY-37). One event at a
        // time, as `push` counts, because a `usize` length has no infallible
        // conversion to `u64`. O(remaining) on every pull: fine for a reference
        // peer, and not how a real adapter should count.
        let remaining = state
            .groups
            .iter()
            .skip(next)
            .flat_map(|group| group.events.iter())
            .fold(0_u64, |count, _| count.saturating_add(1));

        Ok(Pulled::new(
            PushBatch::new(groups),
            MemoryResume {
                next_group: dropped.saturating_add(next),
            },
        )
        .with_waiting(Waiting::counted(remaining)))
    }

    /// Appends each event this peer has never held, skips each it has, and
    /// acknowledges with what it now holds.
    ///
    /// [`Ack::confirmed`] is a per-origin **high-water mark**, not a contiguous
    /// prefix: dedupe is by exact identity, so after a delayed page this peer
    /// can confirm an origin's position 2 while it still lacks position 1.
    /// Read it as "the highest position held", never as "everything up to".
    ///
    /// # Errors
    ///
    /// [`MemoryPeerError::BatchTooLarge`] for a batch over the declared
    /// `max_batch_bytes`, and [`MemoryPeerError::Poisoned`] if the log lock
    /// was poisoned.
    async fn push(&self, batch: &PushBatch) -> Result<Ack, Self::Error> {
        let offered = batch.payload_len();
        if offered > self.limits.max_batch_bytes {
            return Err(MemoryPeerError::BatchTooLarge {
                actual: offered,
                limit: self.limits.max_batch_bytes,
            });
        }

        let mut state = self.state.lock().map_err(|_| MemoryPeerError::Poisoned)?;
        let mut ack = Ack::default();

        for group in &batch.groups {
            // Counted one event at a time rather than from `len()`, because the
            // counts are `u64` on the wire and a `usize` length has no
            // infallible conversion to it.
            let mut fresh: Vec<ReplicatedEvent> = Vec::with_capacity(group.events.len());
            for event in &group.events {
                // One lookup that both answers and records, so an identity
                // offered twice inside one batch is appended once.
                if state.held.insert(event.id) {
                    ack.appended += 1;
                    fresh.push(event.clone());
                } else {
                    ack.skipped += 1;
                }
            }
            if fresh.is_empty() {
                continue;
            }

            for event in &fresh {
                state.seen.advance(event.id.store(), event.id.position());
            }
            state
                .groups
                .push(EventGroup::new(group.guard.clone(), fresh));
        }

        ack.confirmed = state.seen.clone();
        Ok(ack)
    }

    /// The limits this peer was built with, and the floor its own compaction
    /// has set (SY-32).
    fn limits(&self) -> PeerLimits {
        // Read through a poisoned lock rather than failing: `limits` cannot
        // fail, and the floor is one `Copy` assignment made before anything
        // is dropped, so a torn log still holds a floor that over-reports.
        // `None` on poison would claim nothing was forgotten.
        let compaction = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .compaction;
        PeerLimits {
            retention_floor: compaction.map(|compaction| compaction.floor),
            ..self.limits.clone()
        }
    }
}

// The compaction stand-in (SY-32), declared down here for the same reason
// as the impl below: `references/adr/0026` cites the error's lines above.
mod compact;
use compact::Compaction;

// Declared here, at the end, so the lines above keep the numbers cited
// elsewhere. Each class follows from the variant alone (SY-36).
impl crate::Classify for MemoryPeerError {
    fn class(&self) -> crate::FailureClass {
        match self {
            // A torn log does not mend on retry.
            Self::Poisoned => crate::FailureClass::Stop,
            Self::BatchTooLarge { .. } => crate::FailureClass::Split,
            // History below the floor is gone; only a re-seed or an
            // accepted gap moves the edge (SY-32).
            Self::BelowRetentionFloor { .. } => crate::FailureClass::Reseed,
        }
    }
}

#[cfg(test)]
mod classify_tests {
    use super::MemoryPeerError;
    use crate::{Classify, FailureClass};

    /// `Poisoned` is the one class the conformance fixture cannot provoke, so
    /// it is pinned here rather than by SY-36's rule.
    #[test]
    fn a_poisoned_lock_is_stop() {
        assert_eq!(MemoryPeerError::Poisoned.class(), FailureClass::Stop);
    }

    #[test]
    fn a_batch_too_large_is_split() {
        let error = MemoryPeerError::BatchTooLarge {
            actual: 65_537,
            limit: 65_536,
        };
        assert_eq!(error.class(), FailureClass::Split);
    }

    /// Rejects a refusal below the floor classed `Stop` or `Transient`: the
    /// first reads as configuration, the second retries for ever.
    #[test]
    fn a_pull_below_the_floor_is_reseed() {
        let floor = happenstance_core::EventId::new(
            happenstance_core::StoreId::from_bytes([1; 16]),
            happenstance_core::SequencePosition::FIRST,
        );
        let error = MemoryPeerError::BelowRetentionFloor {
            floor,
            from: Some(super::MemoryResume::start()),
        };
        assert_eq!(error.class(), FailureClass::Reseed);
    }
}

#[cfg(test)]
mod dedupe_tests {
    use happenstance_core::{Event, EventId, RecordedAt, SequencePosition, StoreId};

    use super::MemorySyncPeer;
    use crate::{EventGroup, PushBatch, ReplicatedEvent, SyncPeer};

    const ORIGIN: StoreId = StoreId::from_bytes([0x40; 16]);

    fn one(position: SequencePosition) -> PushBatch {
        let event = Event::new("Written", position.to_string().into_bytes())
            .expect("a static event type is valid");
        PushBatch::new(vec![EventGroup::new(
            None,
            vec![ReplicatedEvent::new(
                EventId::new(ORIGIN, position),
                RecordedAt::from_millis(1_800_000_000_000),
                event,
            )],
        )])
    }

    /// A page held in flight lands after a later one, so the origin's first
    /// event arrives after its second. Dedupe is by exact identity (SY-11): a
    /// peer that dedupes by the highest position seen calls the first event
    /// held and drops it, and a downstream peer never sees it (SY-1, SY-24).
    #[tokio::test]
    async fn a_lower_position_arriving_after_a_higher_one_is_appended() {
        let first = SequencePosition::FIRST;
        let second = first.next().expect("the second position exists");
        let peer = MemorySyncPeer::new(StoreId::from_bytes([0x41; 16]));

        let later = peer.push(&one(second)).await.expect("the push fits");
        assert_eq!((later.appended, later.skipped), (1, 0));
        let earlier = peer.push(&one(first)).await.expect("the push fits");
        assert_eq!(
            (earlier.appended, earlier.skipped),
            (1, 0),
            "the peer has never held the origin's first event, so it must append it"
        );
        let again = peer.push(&one(first)).await.expect("the push fits");
        assert_eq!((again.appended, again.skipped), (0, 1), "and only once");
        assert_eq!(peer.group_count().expect("the lock is not poisoned"), 2);
    }

    /// What `push`'s rustdoc says of `Ack::confirmed`: a high-water mark,
    /// which names position 2 while position 1 is still missing.
    #[tokio::test]
    async fn confirmed_is_a_high_water_mark_not_a_prefix() {
        let second = SequencePosition::FIRST
            .next()
            .expect("the second position exists");
        let peer = MemorySyncPeer::new(StoreId::from_bytes([0x41; 16]));

        let ack = peer.push(&one(second)).await.expect("the push fits");
        assert_eq!(ack.confirmed.get(ORIGIN), Some(second));
        assert_eq!(peer.group_count().expect("the lock is not poisoned"), 1);
    }
}

#[cfg(test)]
mod waiting_tests {
    use alloc::vec;
    use alloc::vec::Vec;

    use happenstance_core::{Event, EventId, RecordedAt, SequencePosition, StoreId};

    use super::{MemoryResume, MemorySyncPeer};
    use crate::{EventGroup, PeerLimits, Pulled, ReplicatedEvent, SendSyncPeer, Waiting};

    const ORIGIN: StoreId = StoreId::from_bytes([0x0C; 16]);

    /// A peer holding `count` single-event groups of `payload` bytes each,
    /// seeded rather than pushed, so the limits do not cut the seed.
    fn seeded(limits: PeerLimits, count: usize, payload: usize) -> MemorySyncPeer {
        let peer = MemorySyncPeer::with_limits(StoreId::from_bytes([0x0D; 16]), limits);
        let mut position = SequencePosition::FIRST;
        for _ in 0..count {
            let event = Event::new("Seeded", vec![0_u8; payload]).expect("a valid event");
            let replicated = ReplicatedEvent::new(
                EventId::new(ORIGIN, position),
                RecordedAt::from_millis(1_800_000_000_000),
                event,
            );
            peer.seed(EventGroup::new(None, vec![replicated]))
                .expect("an unpoisoned lock");
            position = position.next().expect("positions left");
        }
        peer
    }

    fn events(count: usize) -> u64 {
        u64::try_from(count).expect("a test-sized count")
    }

    #[tokio::test]
    async fn an_empty_log_answers_nothing() {
        let peer = seeded(PeerLimits::minimum(), 0, 1);

        let pulled = peer.pull(None).await.expect("a pull");

        assert_eq!(pulled.waiting, Waiting::Nothing);
    }

    #[tokio::test]
    async fn a_log_that_fits_one_pull_answers_nothing() {
        let peer = seeded(PeerLimits::minimum(), 3, 1);

        let pulled = peer.pull(None).await.expect("a pull");

        assert_eq!(pulled.batch.events().count(), 3);
        assert_eq!(pulled.waiting, Waiting::Nothing);
    }

    #[tokio::test]
    async fn a_pull_stopped_at_the_limit_counts_the_events_left() {
        let limits = PeerLimits::minimum();
        let seeded_count = limits.max_batch_events + 1;
        let peer = seeded(limits, seeded_count, 1);

        let first = peer.pull(None).await.expect("a first pull");
        let left = seeded_count - first.batch.events().count();
        let second = peer.pull(Some(&first.resume)).await.expect("a second pull");

        assert_eq!(first.waiting, Waiting::counted(events(left)));
        assert_ne!(
            first.waiting,
            Waiting::Nothing,
            "the first pull stopped short"
        );
        assert_eq!(second.batch.events().count(), left);
        assert_eq!(second.waiting, Waiting::Nothing);
    }

    /// A group no budget can admit travels alone, and the pull moves past it
    /// (SY-41). Rejects the stall this peer had: an empty batch on an unmoved
    /// token, for ever (#565).
    #[tokio::test]
    async fn an_oversized_group_is_sent_alone_and_the_next_pull_moves_on() {
        let limits = PeerLimits::minimum();
        let oversized = limits.max_event_bytes + 1;
        let peer = seeded(limits, 2, oversized);

        let first = peer.pull(None).await.expect("a first pull");
        let second = peer.pull(Some(&first.resume)).await.expect("a second pull");

        let sizes = |pulled: &Pulled<MemoryResume>| -> Vec<usize> {
            pulled
                .batch
                .events()
                .map(ReplicatedEvent::payload_len)
                .collect()
        };
        assert_eq!(sizes(&first), [oversized]);
        assert_eq!(first.waiting, Waiting::counted(events(1)));
        assert_eq!(sizes(&second), [oversized]);
        assert_eq!(second.waiting, Waiting::Nothing);
    }

    /// Alone means alone: a group with no payload fits the bytes an oversized
    /// one left, which is none, and still waits for the next pull. Rejects a
    /// peer that only charges the oversized group and carries on filling.
    #[tokio::test]
    async fn nothing_rides_with_an_oversized_group() {
        let limits = PeerLimits::minimum();
        let oversized = limits.max_event_bytes + 1;
        let peer = seeded(limits, 1, oversized);
        let next = SequencePosition::new(2).expect("two is not zero");
        let empty = ReplicatedEvent::new(
            EventId::new(ORIGIN, next),
            RecordedAt::from_millis(1_800_000_000_000),
            Event::new("Seeded", Vec::new()).expect("a valid event"),
        );
        peer.seed(EventGroup::new(None, vec![empty]))
            .expect("an unpoisoned lock");

        let pulled = peer.pull(None).await.expect("a pull");

        assert_eq!(pulled.batch.groups.len(), 1);
        assert_eq!(pulled.waiting, Waiting::counted(events(1)));
    }
}
