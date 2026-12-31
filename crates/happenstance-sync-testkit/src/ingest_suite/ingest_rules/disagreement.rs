//! SY-19's two stores: one set of foreign events, ingested in opposite orders,
//! and what each store's own order still answers.

use alloc::format;
use alloc::vec::Vec;

use happenstance_core::{
    AppendCondition, AppendError, EventStore, Query, QueryItem, SequencePosition, StoreId,
};
use happenstance_sync::{IngestGroup, IngestStore, ReplicatedEvent};

use super::{
    LOCAL, SHIPPED, ensure_foreign, held_once, ingest, opaque, own_identity, read_all, shipped,
};
use crate::violation::{Violation, ensure};

pub(super) const CLAUSE: &str = "SY-19";

/// The origin that numbers its events above any position a rule's store
/// assigns, and the one that numbers its from 1. Together they make origin
/// order and arrival order disagree at one of the two stores, whichever way
/// round the calls go.
const HIGH_ORIGIN: StoreId = StoreId::from_bytes([0x79; 16]);
const LOW_ORIGIN: StoreId = StoreId::from_bytes([0x7A; 16]);
const HIGH_FIRST: u64 = 1_000_000_001;

/// What each origin sent, in its own order.
pub(super) struct Sent {
    high: [ReplicatedEvent; 2],
    low: [ReplicatedEvent; 2],
}

impl Sent {
    pub(super) fn new() -> Result<Self, Violation> {
        let millis = 1_800_000_000_000;
        Ok(Self {
            high: [
                shipped(HIGH_ORIGIN, HIGH_FIRST, millis, b"sy19-high-1", CLAUSE)?,
                shipped(HIGH_ORIGIN, HIGH_FIRST + 1, millis, b"sy19-high-2", CLAUSE)?,
            ],
            low: [
                shipped(LOW_ORIGIN, 1, millis, b"sy19-low-1", CLAUSE)?,
                shipped(LOW_ORIGIN, 2, millis, b"sy19-low-2", CLAUSE)?,
            ],
        })
    }

    pub(super) fn high_then_low(&self) -> [&[ReplicatedEvent]; 2] {
        [&self.high, &self.low]
    }

    pub(super) fn low_then_high(&self) -> [&[ReplicatedEvent]; 2] {
        [&self.low, &self.high]
    }
}

/// Every origin the rule uses is foreign to `store`.
pub(super) async fn ensure_strangers<S: IngestStore>(store: &S) -> Result<(), Violation> {
    ensure_foreign(store, &[HIGH_ORIGIN, LOW_ORIGIN], CLAUSE)
        .await
        .map(drop)
}

/// The two stores are two, or there is no pair to disagree.
pub(super) async fn ensure_apart<S: IngestStore>(one: &S, other: &S) -> Result<(), Violation> {
    let (one, other) = (
        own_identity(one, CLAUSE).await?,
        own_identity(other, CLAUSE).await?,
    );
    ensure(one != other, CLAUSE, || {
        format!("the fixture gave two stores one incarnation, {one}")
    })
}

/// Ingests `arrivals`, one call each, and holds the store to its own arrival
/// order: the events sit in it, and an append condition is judged by it.
pub(super) async fn judge<S: EventStore + IngestStore>(
    store: &S,
    arrivals: [&[ReplicatedEvent]; 2],
) -> Result<(), Violation> {
    for events in arrivals {
        ingest(store, &[IngestGroup::new(events, &[])], CLAUSE).await?;
    }

    let log = read_all(store, CLAUSE).await?;
    let mut landed: Vec<SequencePosition> = Vec::new();
    for sent in arrivals.into_iter().flatten() {
        landed.push(held_once(&log, &sent.event, CLAUSE)?.position);
    }
    ensure(
        landed.is_sorted_by(|before, after| before < after),
        CLAUSE,
        || format!("events are held at {landed:?}, in the order they arrived; that must ascend"),
    )?;

    // Two decisions about what this store shipped. One read everything before
    // the second arrival, so what arrived since must refuse it; one read
    // everything, so nothing may.
    let [first, _] = arrivals;
    let (Some(before_second), Some(head)) = (
        first
            .len()
            .checked_sub(1)
            .and_then(|last| landed.get(last))
            .copied(),
        landed.last().copied(),
    ) else {
        return Err(Violation::new(CLAUSE, "the rule sent no events"));
    };
    let stale = decide(store, b"sy19-stale", before_second).await?;
    ensure(!stale, CLAUSE, || {
        format!(
            "an append whose condition had read up to {before_second} was accepted, although two \
             matching events arrived above it"
        )
    })?;
    let current = decide(store, b"sy19-current", head).await?;
    ensure(current, CLAUSE, || {
        format!(
            "an append whose condition had read up to the head {head} was refused, although \
             nothing arrived above it: the store judged `after` by something other than its own \
             positions"
        )
    })
}

/// Appends one local event unless a shipped event is held above `after`, and
/// answers whether it landed.
async fn decide<S: EventStore>(
    store: &S,
    data: &[u8],
    after: SequencePosition,
) -> Result<bool, Violation> {
    let shipped = QueryItem::of_types([SHIPPED])
        .map_err(|error| Violation::new(CLAUSE, format!("the rule's query is invalid: {error}")))?;
    let condition = AppendCondition::new(Query::from_item(shipped)).after_every_guard(after);
    match store
        .append(&[opaque(LOCAL, data, CLAUSE)?], Some(&condition))
        .await
    {
        Ok(_) => Ok(true),
        Err(AppendError::ConditionViolated(_)) => Ok(false),
        Err(error) => Err(Violation::new(
            CLAUSE,
            format!("the store failed a conditional append: {error}"),
        )),
    }
}
