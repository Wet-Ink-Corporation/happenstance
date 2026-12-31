//! The runner above the port: one edge, driven by its caller (#244).
//!
//! # What is here
//!
//! An [`Edge`] is one replication relationship as the local side sees it: a
//! local store that reads its write groups ([`WriteGroupStore`]) and ingests
//! ([`IngestStore`]), exchanging with one [`SyncPeer`]. [`Edge::step`] does one
//! exchange — pull from the far side and ingest locally, then read the local
//! log above the confirmed watermark and push it — and updates the edge's
//! [`SyncStatus`], which [`Edge::status`] hands back without a round trip.
//! [`Edge::run`] steps until the edge is synced, quiet or halted, waiting out
//! each transient failure through a [`Backoff`] and a [`Sleep`] the caller
//! supplies. Quiet means a step moved nothing new and the far side's count of
//! what is waiting did not fall, so a far side that never says nothing is
//! waiting still lets a run end. An edge that has not yet reached the far
//! side's end since it was built, or since it went back to the start, reads on
//! past up to 1,024 such pages, where the far side answers
//! [`Waiting::Unknown`] and so states no count.
//!
//! # What each failure class does
//!
//! A failed step records its phase and class in [`SyncStatus::last_failure`],
//! and the class decides what the edge does next (SY-36). The runner reads the
//! class; it never infers one.
//!
//! * [`Transient`](crate::FailureClass::Transient): nothing changes, and the
//!   same step can succeed later. [`Edge::run`] waits out a seeded, jittered,
//!   capped delay and retries, and returns the error once the backoff's
//!   attempts are spent, with the edge still running. It never escalates a
//!   transient failure to a stop by counting: a Durable Object that was reset
//!   comes back either as itself, and the edge carries on, or under a new
//!   identity, and the incarnation check stops it.
//! * [`Split`](crate::FailureClass::Split) on a push of several write groups:
//!   the edge halves the events it offers per push, and the next step offers
//!   fewer groups. After 16 pushes have landed it doubles the offer again, back
//!   to what the peer declares and the edge's own buffer allows; each time that
//!   is refused it waits for twice as many, up to 1,024, and starts again from
//!   16 once the larger offer has held. A split refusing **one** group parks
//!   the push, because a group is never cut (SY-30). A split outside the push
//!   parks the edge, because the runner holds no batch there to halve.
//! * [`Park`](crate::FailureClass::Park) of a push of several write groups:
//!   halved as a split is, and the edge is still running. The class does not
//!   say which of them the far side cannot take, so this lands the ones ahead
//!   of it.
//! * [`Park`](crate::FailureClass::Park) of a push of one group: the push parks
//!   ([`EdgeState::PushParked`]). The edge sends nothing more and goes on
//!   pulling, so one write the far side can never take does not cut this side
//!   off from what everyone else wrote (#454). The step that met the refusal
//!   returns it; later steps return `Ok`, so a caller watching for a stuck
//!   push reads the state.
//! * [`Park`](crate::FailureClass::Park) anywhere else: the edge parks
//!   ([`EdgeState::Parked`]).
//! * [`Stop`](crate::FailureClass::Stop): the edge stops ([`EdgeState::Stopped`]).
//! * [`Reseed`](crate::FailureClass::Reseed): the edge stops. From a pull or
//!   a push it stops with [`StopCause::RetentionGap`], which the next section
//!   describes; from any other phase, with [`StopCause::Failure`].
//!
//! A parked or stopped edge does no more I/O: every later step returns
//! [`StepError::Parked`] or [`StepError::Stopped`] at once.
//!
//! # Retention gaps
//!
//! A far side that has forgotten history this edge's token has not reached
//! refuses the pull with class [`Reseed`](crate::FailureClass::Reseed)
//! (SY-32). The edge stops with [`StopCause::RetentionGap`], carrying the far
//! side's [`retention_floor`](crate::PeerLimits::retention_floor) as it read
//! at the refusal, and [`SyncStatus::retention_gap`] reads it back. Nothing
//! from the refused pull lands, and [`Edge::run`] returns without waiting:
//! a retry fails the same way for ever, and pulling from the start would
//! converge on a strict subset in silence. The runner never compares a token
//! with the floor itself; [`RetentionGap`]'s module says why only the peer
//! can.
//!
//! # The incarnation check
//!
//! An answer naming a store other than the one the edge synced with stops the
//! edge before the answer is acted on, and leaves the local log alone (SY-34,
//! ADR-0104). [`IncarnationChanged`] says which store it knew and which
//! answered; the module it lives in says why the check is shaped as it is.
//!
//! # Groups: a push carries the writes the local log was written in
//!
//! A push reads the local log through
//! [`read_groups`](WriteGroupStore::read_groups) and sends **one**
//! [`EventGroup`](crate::EventGroup) per local write group, each whole, with an
//! ingested group's guard back on it (SY-30, SY-39). So a multi-event append is
//! never cut across two pushes, independent appends are never merged into one
//! atomic unit, and
//! a foreign group this edge relays keeps its boundary and its guard. After an
//! acknowledged push, the far side holds every local event at or below
//! [`SyncStatus::confirmed`].
//!
//! A group whose every event the far side sent this edge is not handed back
//! (SY-27, ADR-0130): the push passes over it, and the watermark moves past it.
//! What counts is that this edge pulled it, never where it was written, so an
//! event the far side lacks is offered whoever minted it. The edge remembers
//! the latest 8,192 events it pulled, and at most 16,384. One it has forgotten,
//! has not pulled yet, or never saw because it resumed from a token, is pushed
//! and skipped.
//!
//! A group the peer's limits cannot carry is offered **alone**, never split,
//! and the peer's refusal states its class (SY-36). Here passing over what the
//! peer sent is a necessity: a pull carries an oversized group (SY-41) that the
//! same peer's push limits refuse. So those are remembered past the cap, and
//! the edge offers an oversized group only once a pull has reached the end of
//! the far side's log. An edge built with a saved resume token has not seen
//! what came before the token, so it goes back to the start of that log once
//! before it offers one. A far side that no longer has its start refuses that,
//! and the edge carries on from the token it had and offers the group.
//!
//! An oversized group that landed with a compensation from this edge's merge
//! rule is offered, and parks the push: the far side has not seen the
//! compensation. Rebuilding does not cure that one; raising the limits the far
//! side declares does.
//!
//! # A bounded outbound buffer
//!
//! A step holds at most one push's worth of local events in memory, and the
//! push is capped by the edge's own [buffer](Edge::with_buffer) as well as by
//! the peer's declared [`limits`](SyncPeer::limits): a peer that declares
//! `usize::MAX` events per batch does not make the edge read the whole
//! unconfirmed tail. The local log is the queue; nothing is copied out of it
//! ahead of the push that carries it.
//!
//! # Caller-driven, and nothing spawned
//!
//! `step` and `run` borrow the peer and the store for as long as they run and
//! keep neither. The edge owns only what is *about the link*: the far side's
//! resume token, its incarnation, the status, the identities of what the far
//! side sent (24 bytes an event and what the set adds, until the watermark
//! passes it or newer ones push it out), and the merge rule it was given for
//! what it pulls. Nothing here spawns a task or holds a timer, so the same edge
//! is driven by a test, by a Durable Object's alarm, or by a task the caller
//! spawns on its own runtime; dropping `run`'s future between steps loses
//! nothing a later step does not redo.
//!
//! The bounds are the bare flavours ([`SyncPeer`], [`WriteGroupStore`],
//! [`IngestStore`], [`Sleep`]), the weaker requirement both flavours meet, so
//! the Durable Object's `!Send` store and peer drive an edge unchanged (SY-17).
//! For a peer and store of the `Send` flavours the step's future is `Send` too,
//! given a `Send + Sync` resume token; `tests/flavours.rs` proves both, the
//! second in generic code under `tokio::spawn`.
//!
//! # Adjudication: a rule for what the edge pulls
//!
//! An edge lands what it pulls unjudged unless it is given a merge rule:
//! [`Edge::with_adjudicator`] takes any [`Adjudicate`], and each pulled group
//! then lands in one write with the compensation the rule answers for it
//! (SY-2, SY-7). [`Accept`], the default, judges nothing. The rule judges only
//! the pull; what the edge pushes is the far side's to judge, which a
//! [`StoreSyncPeer`](crate::StoreSyncPeer) does through its own
//! [`with_adjudicator`](crate::StoreSyncPeer::with_adjudicator). So the two
//! directions of one edge take two rules, with no role parameter (SY-9,
//! SY-10). A rule that cannot decide fails the step in
//! [`Phase::Adjudicate`]: nothing in the batch lands, the token stays, and
//! the edge reacts to the rule's class like any other failure (SY-36).
//!
//! # Where the watermark lives
//!
//! SY-31: the per-peer confirmation watermark is written through
//! `ProjectionStore` under the reserved id [`ProjectionId::sync_watermark`]
//! names, never as an event. The edge holds the watermark, the token and the
//! far side's incarnation in memory and does no projection I/O of its own.
//! [`Edge::watermark`] hands the first and the last back as a [`Watermark`],
//! whose [`commit`](Watermark::commit) lands it in the caller's batch beside
//! whatever read model the caller wrote there, and [`Edge::restored`] builds an
//! edge back from one [`Watermark::load`] read. The token stays the caller's to
//! keep or drop ([`Edge::resume_token`], [`Edge::with_resume_token`]): an edge
//! that lost it pulls from the start, and ingest skips what it holds.
//!
//! [`ProjectionId::sync_watermark`]: happenstance_core::ProjectionId::sync_watermark

use alloc::vec::Vec;
use core::num::NonZeroUsize;

use happenstance_core::{SequencePosition, StoreId};

use crate::classify::{Classify, FailureClass};
use crate::ingest::{IngestGroup, IngestStore, Ingested};
use crate::peer::{PeerLimits, Pulled, PushBatch, SyncPeer, Waiting};
use crate::write_group::WriteGroupStore;

mod adjudicate;
mod backoff;
mod drive;
mod echo;
mod error;
mod incarnation;
mod retention;
mod run;
mod split;
mod status;
mod watermark;

use drive::Refusal;
use echo::{Echoes, oversized};
use run::{Page, Run};
use split::SplitCap;

pub use adjudicate::{Accept, Adjudicate, SendAdjudicate};
pub(crate) use adjudicate::{Judged, judge};
pub use backoff::{Backoff, BackoffError, SendSleep, Sleep};
pub use error::{Failure, Phase, StepError, StepFailure};
pub use incarnation::{IncarnationChanged, StopCause};
pub use retention::RetentionGap;
pub use status::{EdgeState, Pending, Stepped, SyncStatus};
pub use watermark::{LoadWatermarkError, Watermark};

/// One replication edge: the local side's view of one peer relationship.
///
/// Generic over the far side's resume token `R` rather than over the peer, so
/// the struct carries no bound and the peer is borrowed per
/// [`step`](Self::step) rather than owned.
///
/// And over the merge rule `A` it applies to what it pulls, [`Accept`] unless
/// [`with_adjudicator`](Self::with_adjudicator) says otherwise. A type
/// parameter rather than a per-step argument, because SY-7 assigns a rule to
/// an edge for its life, and a rule handed to each step could change between
/// two of them. Defaulted, so `Edge<R>` still names the edge that judges
/// nothing.
///
/// # One edge, one peer, for its whole life
///
/// The token is the peer's, and the watermark says what *that* peer
/// acknowledged. Stepped against a different peer, the edge would hand the
/// second peer a token it never minted and skip every local event the first
/// one confirmed. Where the far side names its store on its answers
/// (ADR-0104), the edge catches that: it stops at the first answer from
/// another store ([`StopCause::Incarnation`]). Where it does not, nothing in
/// the type stops it, so it is the caller's to keep: build one edge per peer,
/// and a new edge when a peer is replaced.
///
/// # Examples
///
/// A local store pushes what it holds to a hub and pulls what the hub holds,
/// then reads its status without another round trip:
///
/// ```
/// # #[cfg(not(feature = "memory"))]
/// # fn main() {}
/// # #[cfg(feature = "memory")]
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), Box<dyn core::error::Error>> {
/// use happenstance_core::{Event, EventStore, StoreId};
/// use happenstance_sync::runner::{Edge, EdgeState, Pending};
/// use happenstance_sync::{MemoryIngestStore, MemorySyncPeer};
///
/// let hub = MemorySyncPeer::new(StoreId::from_bytes([2; 16]));
/// let tablet = MemoryIngestStore::new();
/// let taken = tablet
///     .append(&[Event::new("ReadingTaken", &b"{\"celsius\":4}"[..])?], None)
///     .await?;
///
/// let mut edge = Edge::new();
/// let stepped = edge.step(&hub, &tablet).await?;
///
/// assert_eq!(stepped.pushed, 1);
/// let status = edge.status();
/// assert_eq!(status.state, EdgeState::Running);
/// assert_eq!(status.confirmed, Some(taken));
/// assert_eq!(status.pending, Pending::Exactly(0));
/// assert!(status.is_synced());
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct Edge<R, A = Accept> {
    /// Where the next pull resumes; `None` before the first.
    resume: Option<R>,
    status: SyncStatus,
    /// The most local events one push carries, whatever the peer declares.
    buffer: NonZeroUsize,
    /// Lowered by each [`Split`](FailureClass::Split) the edge could halve,
    /// and raised again as pushes land.
    split_cap: SplitCap,
    /// The size of the push in flight, so a split refusing it can be halved.
    offered: Option<Offered>,
    /// The events the far side sent, which a push need not hand back.
    echoes: Echoes,
    /// Whether the last pull reached the end of the far side's log: until it
    /// has, an oversized local group may be an echo not yet recognised.
    caught_up: bool,
    /// Whether the last push was held back for that reason, so a
    /// [`run`](Self::run) reads on instead of ending quiet.
    deferring: bool,
    /// Whether this edge has yet to reach the end of the far side's log, or has
    /// gone back to its start and not reached the end again: until it has, a
    /// page of events the local store already holds says nothing about what
    /// lies behind it (#636). True of an edge given a token too, because a
    /// caller may have saved it before the pages after it landed.
    first_read: bool,
    /// Whether this edge's pulls have covered the far side's log from its
    /// start, which is what makes an unrecognised oversized group its own.
    began: Began<R>,
    /// A refused push that a [`run`](Self::run) has yet to report. Here rather
    /// than in the run, which may end first, on a far side that went away or
    /// because its future was dropped.
    refusal: Refusal,
    /// The merge rule for what this edge pulls (SY-7).
    rule: A,
}

/// Where an edge's pulls began, for telling an echo it has forgotten from a
/// group written here (#602).
#[derive(Debug)]
enum Began<R> {
    /// At the start of the far side's log, or as near to it as that side allows.
    AtTheStart,
    /// At a token kept from an earlier edge, so what lies before it is unknown.
    AtAToken,
    /// At a token, and the edge has gone back to the start to look. It holds
    /// the token it had reached, for a far side that no longer has its start.
    GoneBack(R),
}

/// How many write groups, and events, one push offered.
#[derive(Debug, Clone, Copy)]
struct Offered {
    groups: usize,
    events: usize,
}

impl<R> Default for Edge<R> {
    fn default() -> Self {
        Self::new()
    }
}

impl<R> Edge<R> {
    /// The most local events one push carries unless
    /// [`with_buffer`](Self::with_buffer) says otherwise: eight times
    /// [`PeerLimits::minimum`](crate::PeerLimits::minimum)'s batch.
    pub const DEFAULT_BUFFER: NonZeroUsize = NonZeroUsize::MIN.saturating_add(1023);

    /// An edge that has never exchanged: it pulls from the start of the far
    /// side's log and pushes the local log, except what the far side has just
    /// sent it.
    #[must_use]
    pub const fn new() -> Self {
        Self::resuming(None, None)
    }

    /// An edge resuming from a watermark and a token a caller kept.
    ///
    /// `confirmed` is the first position of the last local write group the far
    /// side holds, as [`SyncStatus::confirmed`] reported it; `resume` is
    /// the token [`resume_token`](Self::resume_token) reported. Both are about
    /// this link only, and where they are stored is SY-31's. Pair it with
    /// [`with_responder`](Self::with_responder), so the resumed edge still
    /// knows which store it synced with.
    ///
    /// Keep the token as well as the watermark where you can. Without it the
    /// edge reads the far side's log from the start, and one
    /// [`run`](Self::run) reads at most 1,024 pages of events it already holds
    /// before it ends, so an edge always rebuilt without a token may never get
    /// past that many.
    ///
    /// An edge resumed with a token still reads from the start once if it meets
    /// a local group over the far side's limits that it does not recognise: the
    /// far side may have sent that group before the token, and only pulling it
    /// again shows that. The same 1,024 pages a run apply, so over a longer log
    /// run the same edge again until [`SyncStatus::is_synced`]: an edge rebuilt
    /// for every run would start that read over each time.
    #[must_use]
    pub const fn resuming(confirmed: Option<SequencePosition>, resume: Option<R>) -> Self {
        Self {
            first_read: true,
            began: if resume.is_none() {
                Began::AtTheStart
            } else {
                Began::AtAToken
            },
            resume,
            status: SyncStatus::resuming(confirmed),
            buffer: Self::DEFAULT_BUFFER,
            split_cap: SplitCap::new(),
            offered: None,
            echoes: Echoes::new(),
            caught_up: false,
            deferring: false,
            refusal: Refusal::None,
            rule: Accept,
        }
    }

    /// The same edge, judging what it pulls by `rule`: each pulled group lands
    /// in one write with the compensation `rule` answers for it (SY-2, SY-7).
    ///
    /// Only the pull: what the edge pushes is the far side's to judge. Give an
    /// edge a rule when its local side is the adjudicator SY-7 assigns for the
    /// facts it pulls, such as a hub that drives its own edge to a spoke.
    ///
    /// The edge holds `rule` by value, and no bound is placed on it here: the
    /// edge is [`Debug`](core::fmt::Debug) only when `B` is, and its step
    /// future is `Send` only for a [`SendAdjudicate`] rule that is
    /// `Send + Sync`.
    ///
    /// # Examples
    ///
    /// ```
    /// use happenstance_sync::runner::{Accept, Edge};
    ///
    /// // `Accept` stands in for a rule of the caller's own; `u64` for the far
    /// // side's resume token.
    /// let edge: Edge<u64, Accept> = Edge::new().with_adjudicator(Accept);
    /// assert!(edge.resume_token().is_none());
    /// ```
    #[must_use]
    pub fn with_adjudicator<B>(self, rule: B) -> Edge<R, B> {
        let Self {
            resume,
            status,
            buffer,
            split_cap,
            offered,
            echoes,
            caught_up,
            deferring,
            first_read,
            began,
            refusal,
            rule: Accept,
        } = self;
        Edge {
            resume,
            status,
            buffer,
            split_cap,
            offered,
            echoes,
            caught_up,
            deferring,
            first_read,
            began,
            refusal,
            rule,
        }
    }

    /// An edge resuming from a kept `watermark`: it pushes what the local log
    /// holds above it, pulls from the start of the far side's log, and stops
    /// at the first answer from a store other than the watermark's peer.
    ///
    /// [`Edge::resuming`] with the watermark's position and no token, then
    /// [`with_responder`](Self::with_responder) with its peer.
    ///
    /// With no token, one [`run`](Self::run) reads at most 1,024 pages of
    /// events the local store already holds, then returns `Ok` with
    /// [`is_synced`](SyncStatus::is_synced) false. Over a longer log, run the
    /// same edge again until it is synced, or its
    /// [push is parked](EdgeState::PushParked) and it never will be. Or keep
    /// the token too and add [`with_resume_token`](Self::with_resume_token).
    #[must_use]
    pub const fn restored(watermark: Watermark) -> Self {
        Self::resuming(Some(watermark.confirmed()), None).with_responder(watermark.peer())
    }
}

impl<R, A> Edge<R, A> {
    /// The same edge, knowing the far side as `responder`: the
    /// [`SyncStatus::responder`] a caller kept. Its first answer from any
    /// other store stops it.
    ///
    /// Without it, a resumed edge pins the first store that answers it, so a
    /// far side restored while the edge was down would go unnoticed.
    #[must_use]
    pub const fn with_responder(mut self, responder: StoreId) -> Self {
        self.status.responder = Some(responder);
        self
    }

    /// The same edge, pulling on from `token`: what
    /// [`resume_token`](Self::resume_token) reported after a step that
    /// returned.
    ///
    /// Use it with [`Edge::restored`], so a restarted edge does not read the
    /// far side's log from the start. The token is the far side's own, so the
    /// library has nowhere to keep it: store it beside your read model, one
    /// per peer, and write it after the step that produced it.
    ///
    /// An old token costs a re-read of what came after it and loses nothing.
    /// A token newer than the local log does lose events: after putting a
    /// store back from a backup, use the token from the same backup, or none.
    ///
    /// If the far side refuses the token, the edge stops, as it does for any
    /// refusal. It does not start again by itself, because events the far side
    /// has since removed would then be missed in silence (SY-32). To start
    /// again on purpose, rebuild the edge without a token.
    ///
    /// The token saves the re-read, not every re-read: [`resuming`](Self::resuming)
    /// says when the edge goes back to the start once.
    ///
    /// # Examples
    ///
    /// ```
    /// use happenstance_core::{SequencePosition, StoreId};
    /// use happenstance_sync::runner::{Edge, Watermark};
    /// use happenstance_sync::wire::ResumeToken;
    ///
    /// let hub = StoreId::from_bytes([2; 16]);
    /// let watermark = Watermark::new(hub, SequencePosition::FIRST);
    /// // Read back from the application's own table.
    /// let token = ResumeToken::new("group:42");
    ///
    /// let edge = Edge::restored(watermark).with_resume_token(token.clone());
    /// assert_eq!(edge.resume_token(), Some(&token));
    /// assert_eq!(edge.watermark(), Some(watermark));
    /// ```
    // Not `const`, unlike its neighbours: it drops the token it replaces, and
    // a generic `R` may have a destructor, which a `const fn` cannot run.
    #[must_use]
    pub fn with_resume_token(mut self, token: R) -> Self {
        self.resume = Some(token);
        self.began = Began::AtAToken;
        self
    }

    /// The same edge, carrying at most `buffer` local events per push, and
    /// holding at most one more than that in memory per step, whatever the
    /// peer's [`limits`](SyncPeer::limits) declare. A single write group larger
    /// than `buffer` is still read and offered whole, alone: the store's own
    /// write limits bound it.
    #[must_use]
    pub const fn with_buffer(mut self, buffer: NonZeroUsize) -> Self {
        self.buffer = buffer;
        self
    }

    /// The edge's status as of its last step. No I/O.
    #[must_use]
    pub const fn status(&self) -> &SyncStatus {
        &self.status
    }

    /// How far this edge has read the far side's log, for a caller that
    /// persists it: the token the next pull resumes from. While the edge reads
    /// from the start again, as [`resuming`](Self::resuming) describes, it is
    /// the token it had before, until it is back at the end. So storing it
    /// after every step is safe. See `resuming` too for when to drop it.
    #[must_use]
    pub const fn resume_token(&self) -> Option<&R> {
        match &self.began {
            Began::GoneBack(reached) => Some(reached),
            Began::AtTheStart | Began::AtAToken => self.resume.as_ref(),
        }
    }

    /// The edge's confirmation watermark, to keep through the projection port
    /// (SY-31): the far side's identity and [`SyncStatus::confirmed`].
    ///
    /// `None` until the edge knows both its peer and a confirmed position:
    /// before the far side has acknowledged a push or sent an event at the head
    /// of the local log, and for good with a far
    /// side that never names its store (ADR-0104), whose watermark has no id
    /// to be kept under. A caller who
    /// knows that peer's identity another way builds one with
    /// [`Watermark::new`].
    #[must_use]
    pub const fn watermark(&self) -> Option<Watermark> {
        match (self.status.responder, self.status.confirmed) {
            (Some(peer), Some(confirmed)) => Some(Watermark::new(peer, confirmed)),
            _ => None,
        }
    }
}

impl<R, A: Adjudicate> Edge<R, A> {
    /// One exchange: pull and ingest, then read and push.
    ///
    /// The pull token, and [`SyncStatus::waiting`], advance only once the
    /// pulled batch has been ingested, and the watermark only past what the far
    /// side has acknowledged or itself sent, so a failure anywhere re-offers the same
    /// events on the next step and loses none. The only local write is the
    /// ingest: a refused push leaves the local log as it was (SY-34).
    ///
    /// Local events are read in their write groups above
    /// [`SyncStatus::confirmed`], one event more than a batch may carry: the
    /// least of the peer's [`limits`](SyncPeer::limits), the edge's
    /// [buffer](Self::with_buffer) and any cap a split left. The groups that
    /// fit are pushed, one [`EventGroup`](crate::EventGroup) each; the run
    /// stops at the first group that does not fit rather than skipping it,
    /// because the watermark is a prefix. If not even the first fits, it is
    /// offered alone, and the peer's refusal states its class: the runner reads
    /// a class and never infers one (SY-36).
    ///
    /// An answer naming a store other than [`SyncStatus::responder`] is not
    /// acted on: a pulled batch is not ingested, and an ack does not move the
    /// watermark.
    ///
    /// Each pulled group is judged by the edge's
    /// [rule](Self::with_adjudicator), with the groups before it in the
    /// batch, before any of them lands; each then lands in one write with
    /// the compensation the rule answered (SY-2). Under [`Accept`] that is
    /// none.
    ///
    /// # Errors
    ///
    /// A [`StepError`] naming the phase that failed and carrying the failure,
    /// [`StepError::Incarnation`] for an answer from another store, or
    /// [`StepError::Adjudicate`] for a rule that could not decide. Its
    /// class is recorded in [`SyncStatus::last_failure`] and acted on as the
    /// [module](self) describes. A parked or stopped edge returns
    /// [`StepError::Parked`] or [`StepError::Stopped`] without any I/O. An edge
    /// whose [push is parked](EdgeState::PushParked) pulls, pushes nothing and
    /// returns `Ok`.
    pub async fn step<P, S>(&mut self, peer: &P, store: &S) -> Result<Stepped, StepFailure<P, S, A>>
    where
        P: SyncPeer<Resume = R>,
        S: WriteGroupStore + IngestStore,
    {
        match self.status.state {
            EdgeState::Running | EdgeState::PushParked(_) => {}
            EdgeState::Parked(failure) => return Err(StepError::Parked(failure)),
            EdgeState::Stopped(cause) => return Err(StepError::Stopped(cause)),
        }
        self.offered = None;
        let outcome = self.exchange(peer, store).await;
        if let Err(error) = &outcome {
            let failure = error.failure();
            let cause = match error {
                StepError::Incarnation(change) => Some(StopCause::Incarnation(*change)),
                // Only the far side can have forgotten history, so only its
                // refusal is a gap; a `Reseed` from any other phase stops on
                // the failure. The floor is read at refusal time, because it
                // can move; the read is synchronous and on the failure path
                // only (SY-32).
                StepError::Pull(_) | StepError::Push(_)
                    if failure.class == FailureClass::Reseed =>
                {
                    Some(StopCause::RetentionGap(RetentionGap::new(
                        failure.phase,
                        peer.limits().retention_floor,
                    )))
                }
                _ => None,
            };
            self.react(failure, cause);
        }
        outcome
    }

    /// Records `failure` and moves the edge to the state its class calls for,
    /// or to `cause` when the step already named why it stops.
    fn react(&mut self, failure: Failure, cause: Option<StopCause>) {
        self.status.last_failure = Some(failure);
        if let Some(cause) = cause {
            self.status.state = EdgeState::Stopped(cause);
            return;
        }
        match failure.class {
            // The state stays as it is: running, or pulling with a parked
            // push, which a dropped pull does not restart.
            FailureClass::Transient => {}
            // A `Park` names a write the far side can never take, and not which
            // one of the batch: halving brings the writes ahead of it home and
            // leaves it alone at the head.
            FailureClass::Split | FailureClass::Park => match self.halved(failure.phase) {
                Some(cap) => self.split_cap.lower(cap),
                None => self.park(failure),
            },
            // A far side's `Reseed` arrives with its gap as `cause`; one from
            // the local store or the edge's rule is a plain stop.
            FailureClass::Stop | FailureClass::Reseed => {
                self.status.state = EdgeState::Stopped(StopCause::Failure(failure));
            }
        }
    }

    /// Parks the direction `failure` leaves stuck: the push alone if the far
    /// side refused it, and otherwise the whole edge, because the push needs
    /// the pull to recognise an echo (SY-41).
    fn park(&mut self, failure: Failure) {
        self.status.state = if failure.phase == Phase::Push {
            // Only a push reads these, and none is made while it is parked.
            // Kept, they would grow with every oversized group pulled from
            // here on. A run may restart the push, and then the edge knows no
            // more than one built with a token.
            self.echoes = Echoes::new();
            let began = core::mem::replace(&mut self.began, Began::AtAToken);
            if let Began::GoneBack(reached) = began {
                // It went back for the push's sake, so it need not finish.
                self.resume = Some(reached);
            }
            EdgeState::PushParked(failure)
        } else {
            EdgeState::Parked(failure)
        };
    }

    /// Restarts a parked push, so the next step offers the refused group again.
    fn restart_push(&mut self) {
        if self.push_is_parked() {
            self.status.state = EdgeState::Running;
        }
    }

    /// Whether the far side has refused this edge's push for good.
    const fn push_is_parked(&self) -> bool {
        matches!(self.status.state, EdgeState::PushParked(_))
    }

    /// Half the events of the push that was refused, if it carried at least
    /// two groups. One group is never cut, and outside the push there is no
    /// batch of the runner's to halve. Each halving offers fewer groups next
    /// time, since a run of several groups under half its events cannot hold
    /// them all, so a run of refusals ends in a park.
    fn halved(&self, phase: Phase) -> Option<NonZeroUsize> {
        let offered = self.offered.filter(|_| phase == Phase::Push)?;
        (offered.groups >= 2)
            .then(|| NonZeroUsize::new(offered.events >> 1).unwrap_or(NonZeroUsize::MIN))
    }

    /// Whether `answered` contradicts the store this edge knows, as a
    /// failure in `phase`.
    fn check(&self, phase: Phase, answered: Option<StoreId>) -> Result<(), IncarnationChanged> {
        match (self.status.responder, answered) {
            (Some(known), Some(answered)) if known != answered => {
                Err(IncarnationChanged::new(phase, known, answered))
            }
            _ => Ok(()),
        }
    }

    /// Pins the far side's incarnation from an answer that took effect, if
    /// none is pinned yet. An answer naming none pins nothing.
    const fn pin(&mut self, answered: Option<StoreId>) {
        if self.status.responder.is_none() {
            self.status.responder = answered;
        }
    }

    async fn exchange<P, S>(&mut self, peer: &P, store: &S) -> Result<Stepped, StepFailure<P, S, A>>
    where
        P: SyncPeer<Resume = R>,
        S: WriteGroupStore + IngestStore,
    {
        let ingested = self.pull_and_ingest(peer, store).await?;
        let pushed = if self.push_is_parked() {
            self.status.pending = self.status.pending.at_least();
            0
        } else {
            self.push_local(peer, store).await?
        };
        Ok(Stepped { ingested, pushed })
    }

    /// One pull from where the edge has got to.
    ///
    /// An edge that went back to the start to look for an echo, and is told the
    /// start is gone, returns to the token it had. That is no gap (SY-32): the
    /// token was good, and everything before it is already here.
    async fn pull<P: SyncPeer<Resume = R>>(&mut self, peer: &P) -> Result<Pulled<R>, P::Error> {
        // The refusal ends with this `match`, before the second await: an
        // error need not be `Send` (ADR-0009), and one held across it would
        // make the step's future `!Send`.
        match peer.pull(self.resume.as_ref()).await {
            Ok(pulled) => return Ok(pulled),
            Err(error) => {
                let reached = core::mem::replace(&mut self.began, Began::AtTheStart);
                match reached {
                    Began::GoneBack(token) if error.class() == FailureClass::Reseed => {
                        self.resume = Some(token);
                    }
                    other => {
                        self.began = other;
                        return Err(error);
                    }
                }
            }
        }
        peer.pull(self.resume.as_ref()).await
    }

    async fn pull_and_ingest<P, S>(
        &mut self,
        peer: &P,
        store: &S,
    ) -> Result<Ingested, StepFailure<P, S, A>>
    where
        P: SyncPeer<Resume = R>,
        S: WriteGroupStore + IngestStore,
    {
        let pulled = self.pull(peer).await.map_err(StepError::Pull)?;
        // Before the ingest: a batch from another incarnation never lands.
        self.check(Phase::Pull, pulled.responder)
            .map_err(StepError::Incarnation)?;
        // Every group judged before any lands: the rule decides, and never
        // writes (SY-2, SY-7).
        let judged = judge(&self.rule, &pulled.batch.groups)
            .await
            .map_err(StepError::Adjudicate)?;
        // One ingest group per pulled group: the far side's atomic units land
        // as atomic units (SY-30), each with its guard, which the store keeps
        // so a relay forwards it, and with its compensation in the same write.
        let groups: Vec<IngestGroup<'_>> = judged.iter().map(Judged::ingest_group).collect();
        let ingested = if groups.is_empty() {
            Ingested::default()
        } else {
            IngestStore::ingest(store, &groups)
                .await
                .map_err(StepError::Ingest)?
        };
        // Here rather than when the step returns, so a push that fails next
        // does not lose what this pull found.
        self.status
            .diverged
            .extend(ingested.diverged.iter().copied());
        // Only once they have landed, as the token: a batch pulled again is
        // remembered again.
        if !self.push_is_parked() {
            self.echoes
                .remember(&pulled.batch.groups, &peer.limits(), &ingested.diverged);
        }
        self.caught_up = pulled.waiting == Waiting::Nothing || pulled.batch.groups.is_empty();
        self.first_read = self.first_read && !self.caught_up;
        if self.caught_up && matches!(self.began, Began::GoneBack(_)) {
            self.began = Began::AtTheStart;
        }
        self.resume = Some(pulled.resume);
        self.status.waiting = pulled.waiting;
        self.pin(pulled.responder);
        Ok(ingested)
    }

    /// The next page to push, with the groups the far side sent taken off its
    /// head and the watermark moved past them. `None`, and the pending count
    /// set, if the head is oversized, and so may be one of those, and no pull
    /// has shown it yet. An edge that began at a token goes back to the start
    /// for that, once.
    async fn page_past_echoes<S: WriteGroupStore>(
        &mut self,
        store: &S,
        declared: &PeerLimits,
        read_limit: NonZeroUsize,
    ) -> Result<Option<Page>, S::Error> {
        loop {
            let read =
                WriteGroupStore::read_groups(store, self.status.confirmed, read_limit).await?;
            let mut page = Page::new(read, read_limit);
            let sent = page
                .groups
                .iter()
                .take_while(|group| self.echoes.hold(group.events()))
                .count();
            for group in page.groups.drain(..sent) {
                self.echoes
                    .forget(group.events().iter().map(|event| event.id));
                self.status.confirmed = Some(group.first());
            }
            let Some(head) = page.groups.first() else {
                if sent > 0 && page.bounded {
                    // Every group was an echo, so the read again finds what
                    // lies behind. Ends, because each pass forgets a group it
                    // remembered.
                    continue;
                }
                return Ok(Some(page));
            };
            // In this order: going back changes the edge, and only a head the
            // far side may refuse is worth it.
            if !oversized(head.events(), declared) || (self.caught_up && !self.go_back()) {
                return Ok(Some(page));
            }
            // Offered now, an echo this edge has yet to pull again would be
            // refused and park the push for good.
            self.status.pending = Pending::AtLeast(head.events().len());
            return Ok(None);
        }
    }

    /// Sends the next pull to the start of the far side's log, if this edge's
    /// pulls began at a token and so never covered what lies before it.
    /// Answers whether it did.
    fn go_back(&mut self) -> bool {
        if !matches!(self.began, Began::AtAToken) {
            return false;
        }
        // A token is here whenever a pull has succeeded, and the caller asks
        // only once one has reached the end.
        let Some(reached) = self.resume.take() else {
            return false;
        };
        self.began = Began::GoneBack(reached);
        self.caught_up = false;
        // The way back to the end is a first read again: most of its pages are
        // held here already, and a run must not take one of them for the end.
        self.first_read = true;
        self.status.waiting = Waiting::Unknown;
        true
    }

    async fn push_local<P, S>(&mut self, peer: &P, store: &S) -> Result<usize, StepFailure<P, S, A>>
    where
        P: SyncPeer<Resume = R>,
        S: WriteGroupStore + IngestStore,
    {
        let declared = peer.limits();
        // Owned twice: `limits` is narrowed to this edge's own batch, and an
        // echo is judged by what the peer itself declared.
        let mut limits = declared.clone();
        // What a push may offer with no split behind it. A peer that declares
        // no events at all is offered one, whose refusal states its class.
        let ceiling = NonZeroUsize::new(limits.max_batch_events)
            .map_or(NonZeroUsize::MIN, |declared| declared.min(self.buffer));
        limits.max_batch_events = limits
            .max_batch_events
            .min(self.split_cap.under(ceiling).get());
        // One past a full batch: enough to tell "this is all of it" from
        // "there is more", without reading the whole unconfirmed tail. The
        // ceiling keeps it finite whatever the peer declares.
        let read_limit = NonZeroUsize::MIN.saturating_add(limits.max_batch_events);
        let page = self
            .page_past_echoes(store, &declared, read_limit)
            .await
            .map_err(StepError::Read)?;
        self.deferring = page.is_none();
        let Some(page) = page else {
            return Ok(0);
        };
        let run = Run::gather(page, &limits, &self.echoes);
        self.status.pending = run.pending(run.events.saturating_add(run.left));
        let Some(last_first) = run.last_first else {
            return Ok(0);
        };

        let pushed = run.events;
        let left_after_push = run.pending(run.left);
        self.offered = Some(Offered {
            groups: run.groups.len(),
            events: run.events,
        });
        let batch = PushBatch::new(run.groups);
        let ack = peer.push(&batch).await.map_err(StepError::Push)?;
        // Before the watermark: an ack from another incarnation confirms
        // nothing this edge can rely on.
        self.check(Phase::Push, ack.responder)
            .map_err(StepError::Incarnation)?;
        self.split_cap.landed(ceiling, pushed);
        self.status.confirmed = Some(last_first);
        self.echoes.forget(run.passed);
        self.status.pending = left_after_push;
        self.status.far_side = ack.confirmed;
        self.pin(ack.responder);
        Ok(pushed)
    }
}
