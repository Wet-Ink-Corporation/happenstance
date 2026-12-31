//! What an edge reports about itself without a round trip.

use alloc::collections::BTreeSet;

use happenstance_core::{EventId, SequencePosition, StoreId};

use super::error::Failure;
use super::incarnation::StopCause;
use super::retention::RetentionGap;
use crate::identity::Watermark;
use crate::ingest::Ingested;
use crate::peer::Waiting;

/// What [`Edge::step`](super::Edge::step) moved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Stepped {
    /// What the local store did with the pulled batch.
    pub ingested: Ingested,
    /// How many local events the far side acknowledged. A `usize`, as
    /// [`Pending`]'s counts and [`Ingested`]'s are.
    pub pushed: usize,
}

/// How many local events sit above the confirmed watermark.
///
/// A step reads at most one batch past the watermark, plus one event, rather
/// than the whole unconfirmed tail: reading the tail on every step costs
/// O(N²/B) over a backlog of N in batches of B, and on a one-shot-HTTP store
/// it puts the whole tail in one response. So a long backlog is reported as a
/// lower bound. Spelled as an enum, not a count beside a flag, so a reader
/// cannot take a bound for an exact figure.
///
/// `#[non_exhaustive]`, so an exact count a store can supply cheaply (a
/// `count(*)`) can be told apart later without breaking a match.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Pending {
    /// Not counted yet: no step has read the local log.
    #[default]
    Unknown,
    /// Exactly this many: the last read reached the end of the local log.
    Exactly(usize),
    /// At least this many: the last read stopped at its limit with more to
    /// come.
    AtLeast(usize),
}

/// One edge's status, as of its last step.
///
/// Held by the edge and updated by every step, so reading it costs no round
/// trip. `#[non_exhaustive]`, so a field added later does not break a reader.
/// SY-32's retention gap is not a field: it is read from `state` by
/// [`retention_gap`](Self::retention_gap), so the two cannot disagree.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SyncStatus {
    /// Running, parked in one direction or both, or stopped, and why.
    pub state: EdgeState,
    /// The far side's store incarnation as this edge knows it: the first
    /// responder named by an answer that took effect, or the one
    /// [`Edge::with_responder`](super::Edge::with_responder) named. `None`
    /// until then, and for good if the far side never names one (ADR-0104).
    ///
    /// An answer naming another store stops the edge
    /// ([`StopCause::Incarnation`]); this field keeps the pinned store, and the
    /// cause names both.
    pub responder: Option<StoreId>,
    /// The [`first`](crate::WriteGroup::first) position of the last local
    /// write group the far side holds. Every local event at or below it, and
    /// every event of that group, was acknowledged on a push, or came from the
    /// far side on this edge (SY-27).
    ///
    /// For a single-event append it is the position `append` returned. A
    /// local [`SequencePosition`], meaningful only in the local store: it is
    /// the watermark SY-31 says is kept through the projection port, and it is
    /// never sent to the far side.
    pub confirmed: Option<SequencePosition>,
    /// How many local events, in write groups above
    /// [`confirmed`](Self::confirmed), are unacknowledged, as of the last
    /// step's read.
    ///
    /// An event the far side sent on this edge counts only where it lies behind
    /// one the push left: until then the watermark cannot pass it.
    ///
    /// While the push is [parked](EdgeState::PushParked) no step reads the
    /// local log, so this is a lower bound from the last one that did.
    pub pending: Pending,
    /// What the far side said it still holds past the last pull's token.
    /// Updated only once that pull's batch has landed locally, and set to
    /// [`Waiting::Unknown`] when the edge goes back to the start of that log.
    pub waiting: Waiting,
    /// What the far side last acknowledged holding, per origin store: its
    /// [`Ack::confirmed`](crate::Ack::confirmed), a high-water mark per origin
    /// rather than a contiguous prefix.
    pub far_side: Watermark,
    /// The phase and class of the most recent failed step, kept after later
    /// steps succeed; `None` if no step has failed.
    pub last_failure: Option<Failure>,
    /// Every identity a pull has offered this edge that the local store holds
    /// with different content, since the edge was built (SY-42): the union of
    /// each step's [`Ingested::diverged`].
    ///
    /// The two sides hold two events under each of these and the edge cannot
    /// repair that, so it keeps exchanging and [`is_synced`](Self::is_synced)
    /// does not read this field. A caller that wants its own event on both
    /// sides appends it again; one that would rather halt stops stepping.
    ///
    /// An edge [restored](super::Edge::restored) without its token re-reads the
    /// far side's log and finds each clash again. One resumed with a token
    /// past the clash does not: only the far side's store then sees it, in its
    /// own ingest's result, and no sync message carries that back.
    pub diverged: BTreeSet<EventId>,
}

impl Pending {
    /// The same count, once events may have been added since it was taken.
    pub(super) const fn at_least(self) -> Self {
        match self {
            Self::Exactly(count) => Self::AtLeast(count),
            other => other,
        }
    }
}

impl SyncStatus {
    pub(super) const fn resuming(confirmed: Option<SequencePosition>) -> Self {
        Self {
            state: EdgeState::Running,
            responder: None,
            confirmed,
            pending: Pending::Unknown,
            waiting: Waiting::Unknown,
            far_side: Watermark::new(),
            last_failure: None,
            diverged: BTreeSet::new(),
        }
    }

    /// Running, with no local event unconfirmed and the far side saying nothing
    /// is waiting, as of the last step.
    #[must_use]
    pub fn is_synced(&self) -> bool {
        self.state == EdgeState::Running
            && self.pending == Pending::Exactly(0)
            && self.waiting == Waiting::Nothing
    }

    /// The retention gap that stopped this edge, if one did (SY-32): the far
    /// side had forgotten history the edge's token had not reached.
    ///
    /// Derived from [`state`](Self::state), so the two cannot disagree, and a
    /// caller that reads only [`EdgeState::Stopped`] still halts.
    #[must_use]
    pub const fn retention_gap(&self) -> Option<RetentionGap> {
        match self.state {
            EdgeState::Stopped(StopCause::RetentionGap(gap)) => Some(gap),
            _ => None,
        }
    }
}

/// Whether an edge still exchanges.
///
/// `#[non_exhaustive]`, so a state added later does not break a `match`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EdgeState {
    /// The next step exchanges.
    Running,
    /// The far side can never take the write group at the head of the push,
    /// so the edge pushes nothing more and goes on pulling. The failure is of
    /// class [`Park`](crate::FailureClass::Park), or a
    /// [`Split`](crate::FailureClass::Split) of one write group, which is
    /// never cut (SY-30).
    ///
    /// The step that met the refusal returned it. Every later step returns
    /// `Ok` with [`Stepped::pushed`] at 0, so **read this state to notice a
    /// stuck push**: [`SyncStatus::is_synced`] stays `false` too. No local
    /// event behind the stuck group reaches the far side, because the
    /// watermark is a prefix. An operator raises the far side's limit, or
    /// accepts the loss, and builds a new edge, which offers the group again.
    /// A push refused because the far side reads an older format version needs
    /// that side upgraded instead, and loses nothing.
    PushParked(Failure),
    /// Something the edge pulled can never land, and the edge does no more
    /// I/O: a failure outside the push of class
    /// [`Park`](crate::FailureClass::Park), or a
    /// [`Split`](crate::FailureClass::Split), since the runner holds no batch
    /// there to halve.
    ///
    /// The whole edge parks, the push too. The pull token is a prefix, so
    /// nothing behind the stuck group can arrive, and the push needs the pull
    /// to tell an oversized group the far side sent from one written here
    /// (SY-41). An operator raises the limit, or accepts the loss, and builds
    /// a new edge. An edge parked because one side reads an older format
    /// version than the other writes needs that side upgraded instead, and
    /// loses nothing.
    Parked(Failure),
    /// The edge halted for the cause named, and does no more I/O. An operator
    /// fixes the cause and builds a new edge. The local log is never touched
    /// on the way (SY-34).
    Stopped(StopCause),
}
