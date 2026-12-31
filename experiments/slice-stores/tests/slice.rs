//! What a device that holds one slice of a hub's log gets, and what it can't.
//!
//! One account has two areas, `shop` and `payroll`, and one rule across both:
//! spending stays within 100. A device may hold `shop` only.

use core::convert::Infallible;
use core::num::NonZeroUsize;
use std::collections::BTreeSet;

use happenstance_core::{AppendCondition, Event, EventId, Query, QueryItem, Tag, Tags};
use happenstance_sync::runner::{Accept, Adjudicate, Edge, EdgeState, StopCause};
use happenstance_sync::{
    EventGroup, IngestGroup, SendIngestStore, SendWriteGroupStore, StoreResume, StoreSyncPeer,
    SyncPeer, WriteGroupStore,
};
use slice_stores::{Slice, Store};

const BUDGET: u64 = 100;

fn tag(value: &str) -> Tag {
    Tag::new(value.to_owned()).expect("a valid tag")
}

fn spent(area: &str, amount: u64) -> Event {
    let tags: Tags = [tag("account:1"), tag(area)].into_iter().collect();
    Event::new("Spent", amount.to_string().into_bytes())
        .expect("a valid type")
        .with_tags(tags)
}

fn amount(event: &Event) -> u64 {
    if event.event_type().as_str() != "Spent" {
        return 0;
    }
    core::str::from_utf8(event.data())
        .ok()
        .and_then(|text| text.parse().ok())
        .expect("an amount")
}

fn ids(store: &Store) -> BTreeSet<EventId> {
    store.log().iter().map(|event| event.id).collect()
}

fn types(store: &Store) -> Vec<String> {
    store
        .log()
        .iter()
        .map(|event| event.event.event_type().as_str().to_owned())
        .collect()
}

/// A store served whole, which is what a device syncs with.
fn whole(store: &Store) -> StoreSyncPeer<Store, Store> {
    StoreSyncPeer::new(store.clone(), store.clone())
}

/// The hub's rule, over the whole log. `answer` is the tag its refusal carries.
struct WithinBudget {
    hub: Store,
    answer: &'static str,
}

impl Adjudicate for WithinBudget {
    type Error = Infallible;

    async fn compensation(
        &self,
        group: &EventGroup,
        earlier: &[EventGroup],
    ) -> Result<Vec<Event>, Infallible> {
        let held: u64 = self.hub.log().iter().map(|held| amount(&held.event)).sum();
        let arriving: u64 = earlier
            .iter()
            .chain([group])
            .flat_map(|group| &group.events)
            .map(|event| amount(&event.event))
            .sum();
        if held + arriving <= BUDGET {
            return Ok(Vec::new());
        }
        let tags: Tags = [tag("account:1"), tag(self.answer)].into_iter().collect();
        Ok(vec![
            Event::new("SpendingReversed", Vec::new())
                .expect("a valid type")
                .with_tags(tags),
        ])
    }
}

/// Steps `edge` until a step moves nothing and nothing is left to push.
async fn settle<A, S>(
    edge: &mut Edge<StoreResume, A>,
    peer: &StoreSyncPeer<Store, Store>,
    store: &S,
) where
    A: Adjudicate,
    S: WriteGroupStore + happenstance_sync::IngestStore,
{
    for _ in 0..20 {
        let _ = edge.step(peer, store).await.expect("the step succeeds");
        if edge.status().is_synced() {
            return;
        }
    }
    panic!("the edge never settled: {:?}", edge.status());
}

#[tokio::test]
async fn a_device_holds_every_write_in_the_slice_and_nothing_else() {
    let hub = Store::default();
    for event in [spent("payroll", 40), spent("shop", 10)] {
        let _ = hub.append(&[event], None).await.expect("it lands");
    }
    // One write across both areas: a unit, so the slice leaves it out whole.
    let _ = hub
        .append(&[spent("shop", 1), spent("payroll", 1)], None)
        .await
        .expect("it lands");
    let _ = hub
        .append(&[spent("shop", 5), spent("shop", 6)], None)
        .await
        .expect("it lands");

    let slice = Store::default();
    let view = Slice::new(hub.clone(), tag("shop"));
    settle(&mut Edge::new(), &whole(&slice), &view).await;
    let device = Store::default();
    settle(&mut Edge::new(), &whole(&slice), &device).await;

    let data: Vec<u64> = device
        .log()
        .iter()
        .map(|event| amount(&event.event))
        .collect();
    assert_eq!(data, [10, 5, 6]);
    assert_eq!(ids(&device), ids(&slice), "SY-28, between these two");
    assert!(ids(&device).is_subset(&ids(&hub)), "the same identities");
}

#[tokio::test]
async fn a_decision_that_missed_hidden_history_is_reversed_and_the_device_hears() {
    let hub = Store::default();
    let _ = hub
        .append(&[spent("payroll", 80)], None)
        .await
        .expect("it lands");
    let (slice, device) = (Store::default(), Store::default());
    let view = Slice::new(hub.clone(), tag("shop"));
    let mut feed = Edge::new().with_adjudicator(WithinBudget {
        hub: hub.clone(),
        answer: "shop",
    });
    let mut link = Edge::new();
    settle(&mut feed, &whole(&slice), &view).await;
    settle(&mut link, &whole(&slice), &device).await;
    assert!(device.log().is_empty(), "it can't see the 80");

    // Within its own view of the budget, so its guard holds and it lands.
    let mine = AppendCondition::new(Query::from_item(
        QueryItem::new(["Spent"], [tag("shop")].into_iter().collect()).expect("a valid item"),
    ));
    let _ = device
        .append(&[spent("shop", 50)], Some(&mine))
        .await
        .expect("nothing the device holds refuses it");

    settle(&mut link, &whole(&slice), &device).await;
    settle(&mut feed, &whole(&slice), &view).await;
    settle(&mut link, &whole(&slice), &device).await;
    assert_eq!(types(&device), ["Spent", "SpendingReversed"]);
}

/// The trap: the hub's own answer is an event like any other, and the slice
/// judges it by the same tag.
#[tokio::test]
async fn an_answer_tagged_outside_the_slice_never_reaches_the_device() {
    let hub = Store::default();
    let _ = hub
        .append(&[spent("payroll", 80)], None)
        .await
        .expect("it lands");
    let (slice, device) = (Store::default(), Store::default());
    let view = Slice::new(hub.clone(), tag("shop"));
    let mut feed = Edge::new().with_adjudicator(WithinBudget {
        hub: hub.clone(),
        answer: "payroll",
    });
    let mut link = Edge::new();
    let _ = device
        .append(&[spent("shop", 50)], None)
        .await
        .expect("it lands");
    settle(&mut link, &whole(&slice), &device).await;
    settle(&mut feed, &whole(&slice), &view).await;
    settle(&mut link, &whole(&slice), &device).await;
    assert!(types(&hub).contains(&"SpendingReversed".to_owned()));
    assert_eq!(types(&device), ["Spent"], "silently wrong");
}

/// Another device, trusted with everything, decided a shop purchase against
/// the payroll. Its event is shown and what it looked at is not.
#[tokio::test]
async fn a_guard_that_names_hidden_history_does_not_travel() {
    let (hub, trusted) = (Store::default(), Store::default());
    let _ = trusted
        .append(&[spent("shop", 9)], None)
        .await
        .expect("it lands");
    let looked_at = AppendCondition::new(Query::from_item(
        QueryItem::tagged([tag("payroll")].into_iter().collect()).expect("a valid item"),
    ));
    let pulled = SyncPeer::pull(&whole(&trusted), None)
        .await
        .expect("a pull");
    for group in &pulled.batch.groups {
        let _ = hub
            .ingest(&[IngestGroup::new(&group.events, &[]).with_guard(Some(&looked_at))])
            .await
            .expect("it lands");
    }
    let guards = |page: happenstance_sync::GroupPage| {
        page.groups
            .iter()
            .map(|group| group.guard().is_some())
            .collect::<Vec<_>>()
    };
    let most = NonZeroUsize::MAX;
    let whole_page = SendWriteGroupStore::read_groups(&hub, None, most).await;
    let view = Slice::new(hub.clone(), tag("shop"));
    let shown = SendWriteGroupStore::read_groups(&view, None, most).await;
    assert_eq!(guards(whole_page.expect("a page")), [true]);
    assert_eq!(guards(shown.expect("a page")), [false]);
}

#[tokio::test]
async fn a_recent_window_is_a_slice_that_starts_late() {
    let hub = Store::default();
    let old = hub
        .append(&[spent("shop", 1)], None)
        .await
        .expect("it lands");
    let _ = hub
        .append(&[spent("shop", 2)], None)
        .await
        .expect("it lands");
    let (slice, device) = (Store::default(), Store::default());
    let view = Slice::new(hub.clone(), tag("shop")).since(old);
    settle(&mut Edge::new(), &whole(&slice), &view).await;
    settle(&mut Edge::new(), &whole(&slice), &device).await;
    assert_eq!(device.log().len(), 1);
}

/// Changing what a device may hold means a new slice store. A device linked to
/// the old one stops, and does not mix the two.
#[tokio::test]
async fn a_changed_slice_stops_the_device_instead_of_mixing() {
    let hub = Store::default();
    for event in [spent("payroll", 7), spent("shop", 10)] {
        let _ = hub.append(&[event], None).await.expect("it lands");
    }
    let (before, after, device) = (Store::default(), Store::default(), Store::default());
    let shop = Slice::new(hub.clone(), tag("shop"));
    settle(&mut Edge::new(), &whole(&before), &shop).await;
    let everything = Slice::new(hub.clone(), tag("account:1"));
    settle(&mut Edge::new(), &whole(&after), &everything).await;

    let mut link = Edge::new();
    settle(&mut link, &whole(&before), &device).await;
    let _ = link
        .step(&whole(&after), &device)
        .await
        .expect_err("another store answered");
    assert!(matches!(
        link.status().state,
        EdgeState::Stopped(StopCause::Incarnation(_))
    ));
    assert_eq!(device.log().len(), 1, "nothing of the new slice landed");
}

/// The cheaper shape that loses: serve the filtered view directly, with no
/// slice store. A device that was up to date never hears of what a wider view
/// adds below its token, and is told that it is synced.
#[tokio::test]
async fn serving_the_view_directly_loses_events_when_it_widens() {
    let hub = Store::default();
    for event in [spent("payroll", 7), spent("shop", 10)] {
        let _ = hub.append(&[event], None).await.expect("it lands");
    }
    let device = Store::default();
    let mut link: Edge<StoreResume, Accept> = Edge::new();
    let narrow = StoreSyncPeer::new(Slice::new(hub.clone(), tag("shop")), hub.clone());
    let wide = StoreSyncPeer::new(Slice::new(hub.clone(), tag("account:1")), hub.clone());
    for _ in 0..3 {
        let _ = link
            .step(&narrow, &device)
            .await
            .expect("the step succeeds");
    }
    for _ in 0..3 {
        let _ = link.step(&wide, &device).await.expect("the step succeeds");
    }
    assert!(link.status().is_synced(), "it believes it has everything");
    assert_eq!(device.log().len(), 1, "and it is missing one of the two");

    // Nor could it tell: the answer names the hub, whose log it does not hold.
    let answer = SyncPeer::pull(&wide, None).await.expect("a pull");
    let named = answer.responder.expect("a responder");
    assert_eq!(named, SendIngestStore::store_id(&hub).await.expect("an id"));
}
