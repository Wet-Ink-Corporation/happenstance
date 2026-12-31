//! SY-41's logs and its walk, kept out of `sync_suite.rs` so the rule there
//! reads as what it checks.
//!
//! The case is an ordinary append written to the far side's own store: more
//! events, or more bytes, than the peer in front of it puts in one batch. No
//! push can carry it there, so the fixture lands it (`land_oversized`).

use alloc::format;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt::Display;

use happenstance_core::{Event, EventId, EventType, RecordedAt, SequencePosition, StoreId};
use happenstance_sync::{
    Classify, EventGroup, FailureClass, PeerLimits, PushBatch, ReplicatedEvent, SyncPeer,
};

use super::MAX_PULLS;
use crate::violation::{Violation, ensure};
use crate::{
    Landed, MAX_PROVOKED_BATCH_BYTES, MAX_PROVOKED_BATCH_EVENTS, SyncFixture, batch_over_the_limit,
};

const SY_41: &str = "SY-41";

/// The store whose large append the far side holds.
const IMPORTER: StoreId = StoreId::from_bytes([0x1D; 16]);
/// The store whose small writes lie either side of it.
const NEIGHBOUR: StoreId = StoreId::from_bytes([0x2E; 16]);
const IMPORTED: EventType = EventType::from_static("RowImported");
const NOTED: EventType = EventType::from_static("NoteTaken");

const RECORDED: RecordedAt = RecordedAt::from_millis(1_800_000_000_000);

/// Which declared limit the oversized group is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Over {
    /// One event more than `max_batch_events`, one byte each.
    Events,
    /// One byte more than `max_batch_bytes`, in events no larger than
    /// `max_event_bytes`.
    Bytes,
}

impl Over {
    /// The group, or `None` if it would pass a cap on what the suite builds
    /// (H-13).
    fn group(self, limits: &PeerLimits) -> Result<Option<EventGroup>, Violation> {
        match self {
            Self::Events => {
                let count = limits.max_batch_events.saturating_add(1);
                if count > MAX_PROVOKED_BATCH_EVENTS {
                    return Ok(None);
                }
                let events = (1_u64..)
                    .take(count)
                    .map(|position| written_by(IMPORTER, IMPORTED, position))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Some(EventGroup::new(None, events)))
            }
            Self::Bytes if limits.max_batch_bytes >= MAX_PROVOKED_BATCH_BYTES => Ok(None),
            Self::Bytes => Ok(batch_over_the_limit(limits)?.groups.into_iter().next()),
        }
    }
}

/// `store`'s event at `position`, one byte of payload.
fn written_by(
    store: StoreId,
    event_type: EventType,
    position: u64,
) -> Result<ReplicatedEvent, Violation> {
    let position = SequencePosition::new(position)
        .ok_or_else(|| Violation::new(SY_41, "the rule's position is zero"))?;
    let event = Event::new(event_type, vec![0_u8]).map_err(|error| {
        Violation::new(SY_41, format!("the rule's own event is invalid: {error}"))
    })?;
    Ok(ReplicatedEvent::new(
        EventId::new(store, position),
        RECORDED,
        event,
    ))
}

/// Writes one oversized group between two small ones to a fresh fixture and
/// follows the peer's tokens. `Landed::RefusedByStore`, having checked
/// nothing, if the group could not be built or the store would not take it.
pub(super) async fn never_stalls<F: SyncFixture>(
    fixture: &F,
    over: Over,
) -> Result<Landed, Violation> {
    let peer = fixture.connect().await;
    let Some(oversized) = over.group(&peer.limits())? else {
        return Ok(Landed::RefusedByStore);
    };
    let before = EventGroup::new(None, vec![written_by(NEIGHBOUR, NOTED, 1)?]);
    let after = EventGroup::new(None, vec![written_by(NEIGHBOUR, NOTED, 2)?]);

    push_small(&peer, &before).await?;
    if fixture.land_oversized(&peer, &oversized).await? == Landed::RefusedByStore {
        return Ok(Landed::RefusedByStore);
    }
    push_small(&peer, &after).await?;

    walk(&peer, over, &oversized, [&before, &after]).await?;
    Ok(Landed::Stored)
}

async fn push_small<P: SyncPeer>(peer: &P, group: &EventGroup) -> Result<(), Violation> {
    // The batch owns its groups, and the walk compares against this one.
    peer.push(&PushBatch::new(vec![group.clone()]))
        .await
        .map(drop)
        .map_err(|error| {
            Violation::new(SY_41, format!("the peer refused a one-event push: {error}"))
        })
}

/// Follows the peer's tokens until all three groups have come back, or until
/// it says loudly that it cannot hand over the oversized one.
///
/// The order is not checked: a peer that buffers a push may log its groups in
/// another order, and which order is SY-23's subject.
async fn walk<P: SyncPeer>(
    peer: &P,
    over: Over,
    oversized: &EventGroup,
    [before, after]: [&EventGroup; 2],
) -> Result<(), Violation> {
    let mut waiting = vec![before, oversized, after];
    let mut resume = None;
    for _ in 0..MAX_PULLS {
        let pulled = match peer.pull(resume.as_ref()).await {
            Ok(pulled) => pulled,
            Err(error) => {
                return refused_loudly(&error, over, waiting.contains(&oversized));
            }
        };
        let page = &pulled.batch.groups;
        ensure(!page.is_empty(), SY_41, || {
            format!(
                "the peer answered a pull with an empty batch while {} groups it holds lie past \
                 the token (one group is over its declared limit on {over:?}): a runner has \
                 nothing to act on, and nothing behind that group ever arrives",
                waiting.len()
            )
        })?;
        ensure(!page.contains(oversized) || page.len() == 1, SY_41, || {
            format!(
                "the peer sent a group over its declared limit on {over:?} in a batch of {} \
                 groups; it travels alone",
                page.len()
            )
        })?;
        for group in page {
            let at = waiting.iter().position(|held| *held == group);
            let Some(at) = at else {
                return Err(Violation::new(
                    SY_41,
                    format!(
                        "the peer handed back a group of {} events that is not one it was given \
                         and had yet to send: a group over the declared limit on {over:?} \
                         travels whole and once",
                        group.events.len()
                    ),
                ));
            };
            waiting.remove(at);
        }
        if waiting.is_empty() {
            return Ok(());
        }
        resume = Some(pulled.resume);
    }
    Err(Violation::new(
        SY_41,
        format!("the peer had not handed back three groups after {MAX_PULLS} pulls"),
    ))
}

/// A refusal is the clause's other arm, if there is something to refuse and
/// its class stops the edge rather than retrying it for ever.
fn refused_loudly<E: Classify + Display>(
    error: &E,
    over: Over,
    oversized_waits: bool,
) -> Result<(), Violation> {
    ensure(oversized_waits, SY_41, || {
        format!("the peer refused a pull with no oversized group left to send: {error}")
    })?;
    ensure(error.class() != FailureClass::Transient, SY_41, || {
        format!(
            "the peer refused a pull at a group over its declared limit on {over:?} as \
             Transient: the group will never fit, so a runner retries it for ever: {error}"
        )
    })
}
