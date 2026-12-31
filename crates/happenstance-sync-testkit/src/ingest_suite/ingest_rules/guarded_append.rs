//! ES-25 beside an ingest: a guarded append, and the pulled event its guard
//! forbids, landing together (#588).
//!
//! # What no other rule asks
//!
//! `happenstance-testkit`'s concurrency family races appends. An ingest is a
//! third way to write an event, usually through a write path of its own, and a
//! store that checks a guard only against its own appends admits a pulled
//! event under it. The two commands then each believe they were first.
//!
//! # How the two overlap
//!
//! [`together`] polls both in one task, so they interleave at every await and
//! the rule needs neither a runtime nor a `Send` bound. A store that never
//! yields inside a write runs one to its end before the other starts, and has
//! no overlap to be wrong about.
//!
//! Which of the two is polled first alternates from seat to seat. A store that
//! refuses the second writer rather than making it wait is conformant (ES-43),
//! and with one fixed order it would refuse every ingest.
//!
//! What the fixture must allow is what the `resolution` module says: a write
//! on one handle may wait for a write on another, but may not block the thread
//! while it does.

use alloc::format;
use alloc::vec::Vec;
use core::fmt::Display;
use core::future::{Future, poll_fn};
use core::pin::pin;
use core::task::Poll;

use happenstance_core::{
    AppendCondition, AppendError, Event, EventId, EventStore, EventType, Query, QueryItem,
    ReadOptions, RecordedAt, SequencePosition, SequencedEvent, StoreId, Tag, Tags, collect,
};
use happenstance_sync::{Classify, FailureClass, IngestGroup, IngestStore, ReplicatedEvent};

use super::{append, ensure_foreign, opaque};
use crate::IngestFixture;
use crate::violation::{Violation, ensure};

/// The clause the rule reports under.
const ES_25: &str = "ES-25";

/// The origin of every pulled event here. `0x84` is the highest another rule
/// of this family uses.
const PEER: StoreId = StoreId::from_bytes([0x85; 16]);

const SEAT_HELD: EventType = EventType::from_static("SeatHeld");
const SEAT_TAKEN: EventType = EventType::from_static("SeatTaken");

/// How many seats are contested. A conformant store passes on every schedule
/// and a broken one is caught only where the two writes overlapped, so one
/// would be luck. The repeats help a store whose timing varies, as one behind
/// a network does. A store that runs wholly in this task shows the rule two
/// schedules, one for each order, however many seats there are.
const DUELS: u64 = 32;

/// The peer's position of the first pulled event, past anything this rule
/// writes, so a store that merges by origin position (SY-5's mistake) still
/// lands it at the tail and is not reported here for that.
const PEER_LOG: u64 = 1_000_000;

/// VT-24's floor on a store's events-per-batch ceiling.
const HISTORY: usize = 128;

/// One seat: the guarded append and the pulled event that contest it.
struct Duel {
    /// What the guarded append requires the store not to hold, anywhere.
    forbidden: Query,
    /// What it writes, which does not match `forbidden`.
    held: Event,
    /// What the ingest lands, which does.
    taken: ReplicatedEvent,
}

impl Duel {
    fn new(seat: u64) -> Result<Self, Violation> {
        let tag = Tag::new(format!("seat:g{seat}")).map_err(misarranged)?;
        let tags: Tags = [tag].into_iter().collect();
        let item = QueryItem::new([SEAT_TAKEN], tags.clone()).map_err(misarranged)?;
        let position = SequencePosition::new(seat.saturating_add(PEER_LOG))
            .ok_or_else(|| misarranged("its origin position is zero"))?;
        Ok(Self {
            forbidden: Query::from_item(item),
            held: opaque(SEAT_HELD, b"es25-held", ES_25)?.with_tags(tags.clone()),
            taken: ReplicatedEvent::new(
                EventId::new(PEER, position),
                RecordedAt::from_millis(1_800_000_000_000),
                opaque(SEAT_TAKEN, b"es25-taken", ES_25)?.with_tags(tags),
            ),
        })
    }
}

/// The rule built something the contract refuses: its own defect, not the
/// store's.
fn misarranged(error: impl Display) -> Violation {
    Violation::new(
        ES_25,
        format!("the rule's own arrangement is invalid: {error}"),
    )
}

/// The whole arrangement, on one fresh fixture.
///
/// # Errors
///
/// A [`Violation`] of ES-25 if the store cannot say who it is, fails a write
/// for any reason but a conflict or a transient refusal, never lands an
/// ingest, loses one it reported, or holds a guarded append above an event its
/// guard forbids.
pub(super) async fn no_guard_is_overtaken_by_an_ingest<F: IngestFixture>(
    open: &impl AsyncFn() -> F,
) -> Result<(), Violation> {
    let fixture = open().await;
    let local = fixture.connect().await;
    let edge = fixture.connect().await;
    ensure_foreign(&local, &[PEER], ES_25).await?;
    append(&local, &unrelated_history()?, ES_25).await?;

    let mut landed = 0_u64;
    let mut overtaken = Vec::new();
    for seat in 0..DUELS {
        let duel = Duel::new(seat)?;
        let opening = if seat.is_multiple_of(2) {
            Opening::Append
        } else {
            Opening::Ingest
        };
        let (held, taken) = contest(&local, &edge, &duel, opening).await?;
        let log = slice(&local, &duel.forbidden).await?;
        // A read that missed the pulled event would make every guard look kept.
        ensure(!taken || !log.is_empty(), ES_25, || {
            format!(
                "the store counted the event pulled for seat {seat} as landed, and a read made \
                 after both writes returned does not hold it"
            )
        })?;
        landed = landed.saturating_add(u64::from(taken));
        overtaken.extend(
            log.first()
                .map(|row| row.position)
                .zip(held)
                .filter(|(forbidden, committed)| forbidden < committed),
        );
    }

    ensure(landed > 0, ES_25, || {
        format!(
            "every one of {DUELS} ingests was refused as transient, so no guard was put to the \
             test"
        )
    })?;
    ensure(overtaken.is_empty(), ES_25, || {
        format!(
            "{} of {DUELS} guarded appends committed above a pulled event their own guard \
             forbids, as (forbidden, committed): {overtaken:?}. The store must reject an append \
             if it holds an event matching the guard, whether that event was appended here or \
             ingested",
            overtaken.len()
        )
    })
}

/// Which write of a duel is polled first.
#[derive(Debug, Clone, Copy)]
enum Opening {
    Append,
    Ingest,
}

/// Runs one duel: where the guarded append committed, if it did, and whether
/// the pulled event landed.
async fn contest<S: EventStore + IngestStore>(
    local: &S,
    edge: &S,
    duel: &Duel,
    opening: Opening,
) -> Result<(Option<SequencePosition>, bool), Violation> {
    let guard = AppendCondition::new(duel.forbidden.clone());
    let groups = [IngestGroup::new(core::slice::from_ref(&duel.taken), &[])];
    let append = local.append(core::slice::from_ref(&duel.held), Some(&guard));
    let ingest = edge.ingest(&groups);
    let (held, taken) = match opening {
        Opening::Append => together(append, ingest).await,
        Opening::Ingest => {
            let (taken, held) = together(ingest, append).await;
            (held, taken)
        }
    };

    let held = match held {
        Ok(position) => Some(position),
        Err(AppendError::ConditionViolated(_) | AppendError::Busy(_)) => None,
        Err(error) => {
            return Err(Violation::new(
                ES_25,
                format!("a guarded append beside an ingest failed: {error}"),
            ));
        }
    };
    let taken = match taken {
        Ok(_) => true,
        Err(error) if error.class() == FailureClass::Transient => false,
        Err(error) => {
            return Err(Violation::new(
                ES_25,
                format!("an ingest beside a guarded append failed: {error}"),
            ));
        }
    };
    Ok((held, taken))
}

/// Drives both futures to their ends in one task, polling `first` first.
async fn together<A: Future, B: Future>(first: A, second: B) -> (A::Output, B::Output) {
    let mut first = pin!(first);
    let mut second = pin!(second);
    let mut left = None;
    let mut right = None;
    poll_fn(|cx| {
        if left.is_none()
            && let Poll::Ready(output) = first.as_mut().poll(cx)
        {
            left = Some(output);
        }
        if right.is_none()
            && let Poll::Ready(output) = second.as_mut().poll(cx)
        {
            right = Some(output);
        }
        match (left.take(), right.take()) {
            (Some(first), Some(second)) => Poll::Ready((first, second)),
            // One is still running: keep what the other answered.
            unfinished => {
                (left, right) = unfinished;
                Poll::Pending
            }
        }
    })
    .await
}

/// History matching no guard here, long enough in its types to spread an index
/// over several pages, so that a store which tracks conflicts by page is not
/// refused by accident. The concurrency family's guard rules write the same.
fn unrelated_history() -> Result<Vec<Event>, Violation> {
    (0..HISTORY)
        .map(|index| {
            let event_type = EventType::new(format!("Filler{index:0200}")).map_err(misarranged)?;
            opaque(event_type, b"es25-history", ES_25)
        })
        .collect()
}

/// Every event `query` matches, in position order.
async fn slice<S: EventStore>(store: &S, query: &Query) -> Result<Vec<SequencedEvent>, Violation> {
    collect(store.read(query, ReadOptions::new()))
        .await
        .map_err(|error| {
            Violation::new(
                ES_25,
                format!("the store refused a read of one seat's slice: {error}"),
            )
        })
}

#[cfg(test)]
mod tests {
    use core::future::ready;
    use core::pin::Pin;
    use core::task::{Context, Poll};

    use happenstance_testkit::block_on;

    use super::together;

    /// Pending `remaining` times, waking itself each time, then ready.
    struct PendingFor(usize);

    impl Future for PendingFor {
        type Output = ();

        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            if self.0 == 0 {
                return Poll::Ready(());
            }
            self.0 -= 1;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }

    #[test]
    fn whichever_ends_first_the_other_is_finished_and_both_are_kept() {
        assert_eq!(block_on(together(ready(1), PendingFor(3))), (1, ()));
        assert_eq!(block_on(together(PendingFor(3), ready(2))), ((), 2));
    }
}
