//! [`Edge::run`]: steps until the edge is synced or halts.
//!
//! Its own file so the step's control flow and the loop that paces it read
//! apart: the step decides what a failure does to the edge, and the loop only
//! decides whether to wait, retry or return.

use core::num::NonZeroU64;

use super::adjudicate::Adjudicate;
use super::backoff::{Backoff, Sleep};
use super::{Edge, EdgeState, StepFailure, Stepped};
use crate::classify::{Classify, FailureClass};
use crate::ingest::IngestStore;
use crate::peer::{SyncPeer, Waiting};
use crate::write_group::WriteGroupStore;

impl<R, A: Adjudicate> Edge<R, A> {
    /// Steps until the edge is synced, or quiet, or halts: a caller-owned
    /// loop, driven on whatever runtime the caller has. Nothing is spawned.
    ///
    /// It returns `Ok` after a step that left the edge
    /// [synced](super::SyncStatus::is_synced), or that left it quiet: the step
    /// pushed nothing, ingested nothing it lacked, and did not read through
    /// echoes toward something waiting. So a far side that cannot say
    /// [`Waiting::Nothing`] still lets the run end.
    /// Call it again to sync again; how often is the caller's.
    ///
    /// Echoes are this edge's own events coming back, as they do on a pull from
    /// the start of the far side's log. A page of them moves nothing, yet the
    /// run reads on while the far side's
    /// [`Waiting::Events`] count falls, because what is
    /// waiting behind them may be new. A count that holds or rises is no
    /// progress, so a far side stuck on one page does not hold the run.
    ///
    /// The run also reads on while the edge holds a push back: it has met an
    /// oversized group in its own log and has not yet read far enough to know
    /// whether the far side sent it (see the [module](super)). And it reads on
    /// while an edge has not reached the far side's end since it was built, or
    /// since it went back to the start to look for such a group, where the far
    /// side answers [`Waiting::Unknown`] and so states no count to fall. It
    /// reads at most 1,024 pages for these two reasons together, then ends
    /// quiet; the next run on the same edge carries on from there. A new edge
    /// built without the [token](super::Edge::resume_token) starts over
    /// instead, and so does one built with it that has to go back.
    ///
    /// An edge that has reached that end once gets no such grace, unless it has
    /// gone back to the start. If the local store then receives a page of the
    /// far side's events over another edge, that page moves nothing here, and
    /// against a far side that answers [`Waiting::Unknown`] the run can end with
    /// later pages unread. Nothing is lost: the next run starts behind that page.
    ///
    /// After a [`Transient`](FailureClass::Transient) failure it waits the
    /// backoff's next delay through `sleep` and steps again, and a successful
    /// step resets the backoff. After a refused push of several write groups it
    /// steps again at once, with a batch of half the size.
    ///
    /// Every pass of the loop either moved an event, lowered the far side's
    /// waiting count, halved the batch, spent a backoff attempt or one of
    /// those pages, or was one of the two a refused push costs once a run, so
    /// the run ends; and it can be dropped between any two awaits without
    /// losing anything a later run does not redo.
    ///
    /// # Errors
    ///
    /// The step error that ended the run: one that parked or stopped the
    /// edge, including [`StepError::Incarnation`](super::StepError::Incarnation),
    /// or the last transient failure once the backoff's attempts are spent.
    /// In that last case a later run carries on from where this one got to:
    /// the remedy for a far side that stays down is the caller's.
    ///
    /// A push the far side can never take ends the run with that refusal, and
    /// parks [only the push](EdgeState::PushParked). The run first pulls what
    /// is there, then offers the write again and returns the answer, so an
    /// application that builds an edge per run still receives everything. The
    /// second offer can take a few pushes: other groups may go with the write,
    /// and a refused batch is halved until the write is alone. If
    /// the run ends before that, the next run on the same edge does it. Once
    /// the refusal has been returned, a later run on that edge pulls and
    /// returns `Ok`.
    ///
    /// # Examples
    ///
    /// A run against a reachable hub ends synced, without waiting at all:
    ///
    /// ```
    /// # #[cfg(not(feature = "memory"))]
    /// # fn main() {}
    /// # #[cfg(feature = "memory")]
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn core::error::Error>> {
    /// use core::time::Duration;
    ///
    /// use happenstance_core::{Event, EventStore, StoreId};
    /// use happenstance_sync::runner::{Backoff, Edge, Sleep};
    /// use happenstance_sync::{MemoryIngestStore, MemorySyncPeer};
    ///
    /// /// The caller's clock. A real one awaits its runtime's timer here —
    /// /// `tokio::time::sleep`, a Durable Object alarm — which the library never
    /// /// names; this run never fails, so it is never called.
    /// struct Clock;
    ///
    /// impl Sleep for Clock {
    ///     async fn sleep(&self, _duration: Duration) {}
    /// }
    ///
    /// let hub = MemorySyncPeer::new(StoreId::from_bytes([2; 16]));
    /// let tablet = MemoryIngestStore::new();
    /// tablet
    ///     .append(&[Event::new("ReadingTaken", &b"{\"celsius\":4}"[..])?], None)
    ///     .await?;
    /// let mut backoff = Backoff::new(Duration::from_millis(100), Duration::from_secs(30), 7)?;
    ///
    /// let mut edge = Edge::new();
    /// edge.run(&hub, &tablet, &mut backoff, &Clock).await?;
    ///
    /// assert!(edge.status().is_synced());
    /// # Ok(())
    /// # }
    /// ```
    pub async fn run<P, S, Z>(
        &mut self,
        peer: &P,
        store: &S,
        backoff: &mut Backoff,
        sleep: &Z,
    ) -> Result<(), StepFailure<P, S, A>>
    where
        P: SyncPeer<Resume = R>,
        S: WriteGroupStore + IngestStore,
        Z: Sleep,
    {
        // The far side's last `Events` count, which a page of echoes must
        // lower to count as progress. Starting from the edge's status, so a run
        // called again against a stuck far side ends at its first step, unless
        // it holds a push back or is on an uncounted first read.
        let mut waiting_before = events_waiting(self.status.waiting);
        // How many quiet pages this run read past, for either reason below.
        let mut read_back = 0_usize;
        // One an earlier run put off and never reported is still owed. One it
        // had already offered again is not: the state says how that went.
        if self.refusal == Refusal::Due {
            self.refusal = Refusal::None;
        }
        loop {
            // The error lives only inside this `match`, which ends before the
            // sleep's await: a `!Send` error (ADR-0009 leaves it unbounded)
            // must not sit in the future across that await, or a run over
            // `Send`-flavour ports could not be spawned. An explicit `drop`
            // before the await was not enough for the compiler's analysis;
            // `tests/flavours.rs`'s `edge_runs_from_generic` is what found it.
            let delay = match self.step(peer, store).await {
                Ok(stepped) => {
                    backoff.reset();
                    let waiting_now = events_waiting(self.status.waiting);
                    let drained = read_through_echoes(&stepped, waiting_before, waiting_now);
                    waiting_before = waiting_now;
                    if self.status.is_synced() {
                        return Ok(());
                    }
                    if moved_nothing_new(&stepped) && !drained {
                        // Quiet, unless the step held a push back for a page
                        // still to come, or the edge is still on its first
                        // read of a log whose far side cannot say how much is
                        // left: ending here would leave the push held, or the
                        // events behind this page unread (#636).
                        let uncounted = self.first_read && self.status.waiting == Waiting::Unknown;
                        if !(self.deferring || uncounted) || read_back >= MAX_READ_BACK {
                            if self.refusal != Refusal::PutOff {
                                return Ok(());
                            }
                            self.refusal = Refusal::Due;
                            self.restart_push();
                            continue;
                        }
                        read_back += 1;
                    }
                    continue;
                }
                Err(error) => {
                    match self.status.state {
                        EdgeState::Running => {}
                        // A dropped pull is worth waiting out here too. Any
                        // other failure is the refusal that parked the push,
                        // which the caller has to see once: now, or after the
                        // pages that are left.
                        EdgeState::PushParked(_) if error.class() == FailureClass::Transient => {}
                        EdgeState::PushParked(_)
                            if self.refusal == Refusal::None && !self.caught_up =>
                        {
                            self.refusal = Refusal::PutOff;
                            continue;
                        }
                        EdgeState::PushParked(_) | EdgeState::Parked(_) | EdgeState::Stopped(_) => {
                            return Err(error);
                        }
                    }
                    match error.class() {
                        FailureClass::Transient => match backoff.next_delay() {
                            Some(delay) => delay,
                            None => return Err(error),
                        },
                        // The step halved the batch; the next one offers fewer
                        // groups.
                        FailureClass::Split | FailureClass::Park => continue,
                        // The step stopped the edge for these, so the state
                        // check above has already returned; kept total all the
                        // same.
                        FailureClass::Stop | FailureClass::Reseed => return Err(error),
                    }
                }
            };
            sleep.sleep(delay).await;
        }
    }
}

/// Where a run stands with a push the far side refused for good.
///
/// Only that there was a refusal: the error itself cannot be kept across the
/// run's awaits, for the reason its loop gives, so the write is offered again
/// to get it back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refusal {
    /// None met, or none yet.
    None,
    /// Met with pages still to pull, and put off until they are read.
    PutOff,
    /// The pages are read and the push is offered again: a refusal now, or
    /// any later one, ends the run.
    Due,
}

/// The most quiet pages one run reads past while it holds back an oversized
/// group it has not recognised, or is on an uncounted first read: 1,024, which
/// is at most 131,072 events at the default limits.
///
/// It covers a far side whose answers show no progress: one that says
/// [`Waiting::Unknown`], or whose count does not fall. A number is then what
/// keeps one stuck on a page from holding the run for ever (H-13).
const MAX_READ_BACK: usize = 1_024;

/// Pushed nothing, and ingested nothing the local store lacked.
const fn moved_nothing_new(stepped: &Stepped) -> bool {
    stepped.pushed == 0 && stepped.ingested.appended == 0 && stepped.ingested.compensated == 0
}

/// The count of a [`Waiting::Events`], and `None` for any other answer.
const fn events_waiting(waiting: Waiting) -> Option<NonZeroU64> {
    match waiting {
        Waiting::Events(count) => Some(count),
        Waiting::Nothing | Waiting::Unknown => None,
    }
}

/// The step skipped echoes and the far side's count of what waits behind them
/// fell: strictly below the last count, or first stated now. Strictly, so the
/// run ends against a far side whose count holds.
fn read_through_echoes(
    stepped: &Stepped,
    before: Option<NonZeroU64>,
    now: Option<NonZeroU64>,
) -> bool {
    stepped.ingested.skipped > 0
        && match (before, now) {
            (Some(before), Some(now)) => now < before,
            (None, Some(_)) => true,
            (_, None) => false,
        }
}
