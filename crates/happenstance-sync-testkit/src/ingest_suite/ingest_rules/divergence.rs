//! SY-42's arrangements: an identity the store holds, offered again with
//! different content.

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use happenstance_core::{Event, EventId, EventStore, EventType, RecordedAt, StoreId, Tag};
use happenstance_sync::{IngestGroup, IngestStore, Ingested, ReplicatedEvent};

use super::{
    LOCAL, append, ensure_counts, ensure_foreign, ensure_unchanged, held_once, observe, opaque,
    read_all, shipped,
};
use crate::IngestFixture;
use crate::violation::{Violation, ensure};

/// SY-42, the clause every check here reports under.
const SY_42: &str = "SY-42";

/// SY-42's origin, the next free one after SY-40's.
const REUSED_ORIGIN: StoreId = StoreId::from_bytes([0x7F; 16]);

/// When the rule's foreign events were recorded at their origin: not a whole
/// second, so a store that compares a rounded time reports a re-delivery.
const RECORDED: i64 = 1_800_000_000_123;

/// Offers `groups`, which the store must accept, and must answer with
/// `expected` as its report.
async fn offer<S: IngestStore>(
    store: &S,
    groups: &[IngestGroup<'_>],
    expected: &BTreeSet<EventId>,
    what: &str,
) -> Result<Ingested, Violation> {
    let ingested = store.ingest(groups).await.map_err(|error| {
        Violation::new(
            SY_42,
            format!(
                "the store refused {what}: {error}; an identity it holds with different content \
                 is skipped and reported, and the call succeeds"
            ),
        )
    })?;
    ensure(ingested.diverged == *expected, SY_42, || {
        format!(
            "{what} was reported as [{}]; the identities held with different content are [{}], \
             every one of them and no re-delivery",
            named(&ingested.diverged),
            named(expected)
        )
    })?;
    Ok(ingested)
}

/// `ids`, readable in a violation.
fn named(ids: &BTreeSet<EventId>) -> String {
    let ids: Vec<String> = ids.iter().map(EventId::to_string).collect();
    ids.join(", ")
}

/// A foreign event at origin `position` carrying metadata and a tag.
fn dressed(position: u64, data: &[u8]) -> Result<ReplicatedEvent, Violation> {
    let mut sent = shipped(REUSED_ORIGIN, position, RECORDED, data, SY_42)?;
    sent.event = sent
        .event
        .with_metadata(b"sy42-metadata".to_vec())
        .with_tags([Tag::from_static("item:sy42")].into_iter().collect());
    Ok(sent)
}

/// `held`'s identity and recorded time under another `event`.
fn reused(held: &ReplicatedEvent, event: Event) -> ReplicatedEvent {
    ReplicatedEvent::new(held.id, held.recorded_at, event)
}

/// Arrangement (a): seven foreign events land, are offered again unchanged,
/// and are then offered beside a new one with six of them altered in one
/// field each.
pub(super) async fn each_field_that_differs<F: IngestFixture>(
    fixture: &F,
) -> Result<(), Violation> {
    let store = fixture.connect().await;
    ensure_foreign(&store, &[REUSED_ORIGIN], SY_42).await?;
    // The first carries no metadata and no tag, so a store whose comparison
    // takes an absent value for an unknown one reports a re-delivery.
    let sent = [
        shipped(REUSED_ORIGIN, 1, RECORDED, b"sy42-a-1", SY_42)?,
        dressed(2, b"sy42-a-2")?,
        dressed(3, b"sy42-a-3")?,
        dressed(4, b"sy42-a-4")?,
        dressed(5, b"sy42-a-5")?,
        dressed(6, b"sy42-a-6")?,
        shipped(REUSED_ORIGIN, 7, RECORDED, b"sy42-a-7", SY_42)?,
    ];
    let none = BTreeSet::new();
    let what = "seven new foreign events";
    let landed = offer(&store, &[IngestGroup::new(&sent, &[])], &none, what).await?;
    ensure_counts(landed, (7, 0, 0), what, SY_42)?;
    let before = observe(&store, SY_42).await?;

    let what = "the same seven events again, unchanged";
    let again = offer(&store, &[IngestGroup::new(&sent, &[])], &none, what).await?;
    ensure_counts(again, (0, 7, 0), what, SY_42)?;
    ensure_unchanged(&store, &before, what, SY_42).await?;

    let [same, payload, kind, metadata, tags, time, absent] = sent;
    let altered_payload = reused(&payload, dressed(2, b"sy42-a-2-altered")?.event);
    let altered_kind = reused(
        &kind,
        dressed_as(EventType::from_static("Reshipped"), b"sy42-a-3")?,
    );
    let altered_metadata = reused(
        &metadata,
        dressed(4, b"sy42-a-4")?
            .event
            .with_metadata(b"sy42-metadata-altered".to_vec()),
    );
    let altered_tags = reused(
        &tags,
        dressed(5, b"sy42-a-5")?.event.with_tags(
            [Tag::from_static("item:sy42-altered")]
                .into_iter()
                .collect(),
        ),
    );
    let mut altered_time = dressed(6, b"sy42-a-6")?;
    altered_time.recorded_at = RecordedAt::from_millis(RECORDED + 1);
    let altered_absent = reused(
        &absent,
        opaque(super::SHIPPED, b"sy42-a-7", SY_42)?.with_metadata(b"sy42-metadata".to_vec()),
    );
    let expected = BTreeSet::from([
        payload.id,
        kind.id,
        metadata.id,
        tags.id,
        time.id,
        absent.id,
    ]);
    // Two groups, a re-delivery at the head of the first and a new event
    // behind every clash, so a store that stops at a clash loses it.
    let first = [same, altered_payload, altered_kind, altered_metadata];
    let second = [
        altered_tags,
        altered_time,
        altered_absent,
        dressed(8, b"sy42-a-8")?,
    ];
    let what = "six reused identities, each differing in one field, beside a re-delivery and a \
                new event";
    let groups = [
        IngestGroup::new(&first, &[]),
        IngestGroup::new(&second, &[]),
    ];
    let mixed = offer(&store, &groups, &expected, what).await?;
    ensure_counts(mixed, (1, 7, 0), what, SY_42)?;

    let after = read_all(&store, SY_42).await?;
    let [.., new] = &second;
    held_once(&after, &new.event, SY_42)?;
    ensure(after.starts_with(&before.log), SY_42, || {
        format!(
            "{what} changed the events already held: {:?} became {after:?}; the event held under \
             a reused identity stays as it was",
            before.log
        )
    })
}

/// An event of `event_type` with [`dressed`]'s metadata and tag.
fn dressed_as(event_type: EventType, data: &[u8]) -> Result<Event, Violation> {
    Ok(opaque(event_type, data, SY_42)?
        .with_metadata(b"sy42-metadata".to_vec())
        .with_tags([Tag::from_static("item:sy42")].into_iter().collect()))
}

/// Arrangements (b) and (c), on one fixture: one of the store's own events
/// comes back as another event, which is the device that went back and
/// appended again; then one call carries an identity twice.
pub(super) async fn an_own_identity_and_a_repeat<F: IngestFixture>(
    fixture: &F,
) -> Result<(), Violation> {
    let store = fixture.connect().await;
    ensure_foreign(&store, &[REUSED_ORIGIN], SY_42).await?;
    let mine = [
        opaque(LOCAL, b"sy42-b-1", SY_42)?,
        opaque(LOCAL, b"sy42-b-2", SY_42)?,
    ];
    append(&store, &mine, SY_42).await?;
    let before = observe(&store, SY_42).await?;
    let [first, second] = &mine;
    let first = held_once(&before.log, first, SY_42)?;
    let second = held_once(&before.log, second, SY_42)?;
    let echo = [
        ReplicatedEvent::new(
            first.id,
            first.recorded_at,
            opaque(LOCAL, b"sy42-b-1-lost", SY_42)?,
        ),
        // The echo owns its event, as a pulled one does.
        ReplicatedEvent::new(second.id, second.recorded_at, second.event.clone()),
    ];
    let what = "one of the store's own identities under another event, and a true echo";
    let expected = BTreeSet::from([first.id]);
    let echoed = offer(&store, &[IngestGroup::new(&echo, &[])], &expected, what).await?;
    ensure_counts(echoed, (0, 2, 0), what, SY_42)?;
    ensure_unchanged(&store, &before, what, SY_42).await?;

    a_repeat_inside_one_call(&store).await
}

/// Arrangement (c): two new identities, each twice in one call with different
/// content, once inside a group and once across two. The first of each lands
/// and the second is reported.
async fn a_repeat_inside_one_call<S: EventStore + IngestStore>(store: &S) -> Result<(), Violation> {
    let together = [
        shipped(REUSED_ORIGIN, 21, RECORDED, b"sy42-c-1", SY_42)?,
        shipped(REUSED_ORIGIN, 21, RECORDED, b"sy42-c-1-again", SY_42)?,
        shipped(REUSED_ORIGIN, 22, RECORDED, b"sy42-c-2", SY_42)?,
    ];
    let apart = [shipped(
        REUSED_ORIGIN,
        22,
        RECORDED,
        b"sy42-c-2-again",
        SY_42,
    )?];
    let [one, _, two] = &together;
    let expected = BTreeSet::from([one.id, two.id]);
    let what = "two new identities, each twice in one call with different content";
    let groups = [
        IngestGroup::new(&together, &[]),
        IngestGroup::new(&apart, &[]),
    ];
    let landed = offer(store, &groups, &expected, what).await?;
    ensure_counts(landed, (2, 2, 0), what, SY_42)?;
    let log = read_all(store, SY_42).await?;
    held_once(&log, &one.event, SY_42)?;
    held_once(&log, &two.event, SY_42)?;
    Ok(())
}
