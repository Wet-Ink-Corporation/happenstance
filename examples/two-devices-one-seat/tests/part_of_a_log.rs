//! What `part_of_a_log` claims, one claim at a time, on SQLite files of each
//! test's own. This target is what runs the program in the gate: cargo builds
//! an example and does not run it.

#[cfg(test)]
mod claims {
    use std::collections::BTreeSet;
    use std::fs;
    use std::num::NonZeroUsize;
    use std::path::PathBuf;

    use happenstance::{
        AppendCondition, Event, EventId, EventStore, Query, QueryItem, RecordedAt,
        SequencePosition, StoreId, Tags,
    };
    use happenstance_sqlite::event_store::SqliteEventStore;
    use happenstance_sync::runner::{EdgeState, StopCause};
    use happenstance_sync::{
        FailureClass, GroupPage, IngestGroup, IngestStore, ReplicatedEvent, WriteGroupStore,
    };
    use two_devices_one_seat::part_of_a_log::{
        Area, BudgetError, PartError, Slice, SliceStore, Till, area_tag, log, spend, spent,
        storage, tell, total_in,
    };

    /// A directory of this test's own, removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(test: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "happenstance-part-of-a-log-test-{}-{test}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("a scratch directory");
            Self(path)
        }

        fn hub(&self) -> SqliteEventStore {
            SqliteEventStore::open(self.0.join("hub.db")).expect("a fresh hub")
        }

        fn shop(&self, hub: &SqliteEventStore) -> SliceStore {
            SliceStore::open(&self.0.join("shop.db"), hub, Area::Shop, None).expect("a slice store")
        }

        fn till(&self, shop: &SliceStore) -> Till {
            Till::open(&self.0.join("till.db"), shop).expect("a device")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_dir_all(&self.0) {
                eprintln!("could not remove {}: {error}", self.0.display());
            }
        }
    }

    async fn ids(store: &SqliteEventStore) -> BTreeSet<EventId> {
        let log = log(store).await.expect("the log reads");
        log.iter().map(|event| event.id).collect()
    }

    async fn types(store: &SqliteEventStore) -> Vec<String> {
        let log = log(store).await.expect("the log reads");
        log.iter()
            .map(|event| event.event_type().as_str().to_owned())
            .collect()
    }

    /// A hub with 80 spent on the payroll, and a till that can't see it and
    /// spent 50 in the shop. `answer` is the area the hub's reversal is tagged
    /// with.
    async fn a_till_that_missed_the_payroll(
        dir: &Scratch,
        answer: Area,
    ) -> (SqliteEventStore, Till) {
        let hub = dir.hub();
        spend(&hub, Area::Payroll, 80).await.expect("within budget");
        let file = dir.0.join("shop.db");
        let mut shop =
            SliceStore::answering(&file, &hub, Area::Shop, None, answer).expect("a slice store");
        let mut till = dir.till(&shop);
        shop.feed().await.expect("fed");
        till.sync().await.expect("synced");
        assert!(ids(till.store()).await.is_empty(), "the 80 is hidden");
        spend(till.store(), Area::Shop, 50)
            .await
            .expect("nothing the till holds refuses it");
        till.sync().await.expect("pushed");
        shop.feed().await.expect("judged");
        till.sync().await.expect("synced");
        (hub, till)
    }

    #[tokio::test]
    async fn a_device_holds_every_write_in_the_slice_and_nothing_else() {
        let dir = Scratch::new("slice");
        let hub = dir.hub();
        spend(&hub, Area::Payroll, 40).await.expect("within budget");
        let mine = spend(&hub, Area::Shop, 10).await.expect("within budget");
        let across = [Area::Shop, Area::Payroll].map(|area| spent(area, 1).expect("valid"));
        let split = EventStore::append(&hub, &across, None)
            .await
            .expect("it lands");
        let pair = [5, 6].map(|amount| spent(Area::Shop, amount).expect("valid"));
        EventStore::append(&hub, &pair, None)
            .await
            .expect("it lands");

        let mut shop = dir.shop(&hub);
        let mut till = dir.till(&shop);
        shop.feed().await.expect("fed");
        till.sync().await.expect("synced");

        // Everything but the payroll's 40 and both halves of the split write,
        // under the identities the hub gave them.
        let expected: BTreeSet<EventId> = log(&hub)
            .await
            .expect("the log reads")
            .iter()
            .filter(|event| event.position == mine || event.position > split)
            .map(|event| event.id)
            .collect();
        assert_eq!(expected.len(), 3, "the 10, the 5 and the 6");
        assert_eq!(ids(till.store()).await, expected);
    }

    #[tokio::test]
    async fn a_decision_that_missed_hidden_history_is_reversed_and_the_device_hears() {
        let dir = Scratch::new("reversed");
        let (hub, till) = a_till_that_missed_the_payroll(&dir, Area::Shop).await;
        assert_eq!(types(till.store()).await, ["Spent", "SpendingReversed"]);
        assert_eq!(total_in(&hub, None).await.expect("a total"), 80);
    }

    /// The trap: the hub's answer is an event like any other, and the slice
    /// judges it by the same tag.
    #[tokio::test]
    async fn an_answer_tagged_outside_the_slice_never_reaches_the_device() {
        let dir = Scratch::new("unheard");
        let (hub, till) = a_till_that_missed_the_payroll(&dir, Area::Payroll).await;
        assert!(types(&hub).await.contains(&"SpendingReversed".to_owned()));
        assert_eq!(types(till.store()).await, ["Spent"], "nothing reports it");
    }

    /// Three writes in one push, with 50 spent already: 30 fits, 40 more does
    /// not, and 20 still does. A rule that ignored the writes before each one,
    /// or that counted the reversed 40, would answer differently.
    #[tokio::test]
    async fn writes_pushed_together_are_judged_in_order() {
        let dir = Scratch::new("together");
        let hub = dir.hub();
        spend(&hub, Area::Payroll, 50).await.expect("within budget");
        let mut shop = dir.shop(&hub);
        let mut till = dir.till(&shop);
        for amount in [30, 40, 20] {
            spend(till.store(), Area::Shop, amount)
                .await
                .expect("within budget here");
        }
        till.sync().await.expect("pushed");
        shop.feed().await.expect("judged");
        assert_eq!(
            types(&hub).await,
            ["Spent", "Spent", "Spent", "SpendingReversed", "Spent"]
        );
        assert_eq!(total_in(&hub, None).await.expect("a total"), 100);
    }

    /// A rebuilt edge reads the slice store from its start, so the hub's own 40
    /// comes back in the same batch as the till's 30. A rule that counted it a
    /// second time would find 110 spent and reverse the 30.
    #[tokio::test]
    async fn what_the_hub_already_holds_is_not_counted_again() {
        let dir = Scratch::new("again");
        let hub = dir.hub();
        spend(&hub, Area::Shop, 40).await.expect("within budget");
        let mut shop = dir.shop(&hub);
        let mut till = dir.till(&shop);
        shop.feed().await.expect("fed");
        till.sync().await.expect("synced");
        spend(till.store(), Area::Shop, 30)
            .await
            .expect("within budget");
        till.sync().await.expect("pushed");
        dir.shop(&hub).feed().await.expect("fed by a rebuilt edge");
        assert_eq!(types(&hub).await, ["Spent", "Spent"]);
    }

    #[tokio::test]
    async fn a_push_outside_the_slice_is_refused_and_the_device_still_hears() {
        let dir = Scratch::new("outside");
        let hub = dir.hub();
        let mut shop = dir.shop(&hub);
        let mut till = dir.till(&shop);
        spend(till.store(), Area::Shop, 3)
            .await
            .expect("within budget");
        let hidden = spent(Area::Payroll, 1).expect("valid");
        EventStore::append(till.store(), &[hidden], None)
            .await
            .expect("a device's own log takes anything");
        till.sync()
            .await
            .expect("a parked push is not a failed sync");
        let state = till.state();
        assert!(
            matches!(state, EdgeState::PushParked(failure) if failure.class == FailureClass::Park),
            "{state:?}"
        );
        assert_eq!(ids(shop.store()).await.len(), 1, "the 3, and not the 1");

        spend(&hub, Area::Shop, 2).await.expect("within budget");
        shop.feed().await.expect("fed");
        till.sync().await.expect("still pulling");
        assert_eq!(ids(till.store()).await.len(), 3);
        assert_eq!(ids(&hub).await.len(), 2, "the 1 never reached the hub");
    }

    /// A device writes its own file, so it can put an event there under the
    /// hub's identity. Let through, that event stops the hub's edge, and with it
    /// everyone who syncs this slice.
    #[tokio::test]
    async fn a_push_that_claims_to_be_the_hubs_is_refused_and_the_hub_goes_on() {
        let dir = Scratch::new("forged");
        let hub = dir.hub();
        let first = spend(&hub, Area::Shop, 1).await.expect("within budget");
        let mut shop = dir.shop(&hub);
        let mut till = dir.till(&shop);
        let later = first.next().and_then(SequencePosition::next).expect("room");
        let forged = [ReplicatedEvent::new(
            EventId::new(hub.store_id(), later),
            RecordedAt::from_millis(0),
            spent(Area::Shop, 5).expect("valid"),
        )];
        IngestStore::ingest(till.store(), &[IngestGroup::new(&forged, &[])])
            .await
            .expect("a device's own log takes anything");
        till.sync().await.expect("a parked push");
        assert!(matches!(till.state(), EdgeState::PushParked(_)));
        shop.feed().await.expect("the hub's edge goes on");

        // What it pulled is the hub's too, and sending that back is no claim.
        let mut honest = Till::open(&dir.0.join("honest.db"), &shop).expect("a device");
        honest.sync().await.expect("synced");
        drop(honest);
        let mut rebuilt = Till::open(&dir.0.join("honest.db"), &shop).expect("the same device");
        rebuilt.sync().await.expect("synced");
        assert_eq!(rebuilt.state(), EdgeState::Running);
    }

    /// What a till may write is spending in the shop that reads as an amount.
    /// Each of these got past a check that looked only for the shop's tag.
    #[tokio::test]
    async fn a_till_may_write_nothing_but_the_shops_spending() {
        let shop_tags = spent(Area::Shop, 0).expect("valid").tags().clone();
        let both: Tags = shop_tags
            .iter()
            .cloned()
            .chain([area_tag(Area::Payroll).expect("valid")])
            .collect();
        let pushed = [
            ("note", "NoteAdded", "closed early", shop_tags.clone()),
            ("garbled", "Spent", "ten", shop_tags.clone()),
            ("over", "Spent", "101", shop_tags.clone()),
            ("reversal", "SpendingReversed", "5", shop_tags),
            ("two-areas", "Spent", "5", both),
        ];
        for (name, event_type, payload, tags) in pushed {
            let dir = Scratch::new(name);
            let hub = dir.hub();
            let mut shop = dir.shop(&hub);
            let mut till = dir.till(&shop);
            let event = Event::new(event_type, payload.as_bytes()).expect("valid");
            EventStore::append(till.store(), &[event.with_tags(tags)], None)
                .await
                .expect("a device's own log takes anything");
            till.sync().await.expect("a parked push");
            assert!(
                matches!(till.state(), EdgeState::PushParked(_)),
                "{name}: {:?}",
                till.state()
            );
            shop.feed().await.expect("the hub's edge goes on");
            assert!(ids(&hub).await.is_empty(), "{name} reached the hub");
        }
    }

    /// The server may put other kinds of event in a slice. They are not
    /// spending, whatever their payload looks like.
    #[tokio::test]
    async fn the_rule_passes_over_events_that_are_not_its_own() {
        let dir = Scratch::new("other");
        let hub = dir.hub();
        let mut shop = dir.shop(&hub);
        let tags = spent(Area::Shop, 0).expect("valid").tags().clone();
        for payload in ["500", "closed early"] {
            let note = Event::new("NoteAdded", payload.as_bytes()).expect("valid");
            EventStore::append(shop.store(), &[note.with_tags(tags.clone())], None)
                .await
                .expect("it lands");
        }
        shop.feed().await.expect("nothing to judge");
        assert_eq!(types(&hub).await, ["NoteAdded", "NoteAdded"]);
    }

    /// Nothing judges what the hub writes itself, so its own decision has to
    /// read both areas.
    #[tokio::test]
    async fn a_decision_at_the_hub_counts_every_area() {
        let dir = Scratch::new("at-the-hub");
        let hub = dir.hub();
        spend(&hub, Area::Payroll, 80).await.expect("within budget");
        let refused = spend(&hub, Area::Shop, 50).await;
        assert!(
            matches!(refused, Err(BudgetError::OverBudget { known: 80, .. })),
            "{refused:?}"
        );
    }

    /// A sum kept in an entry's own width would stay at its ceiling on both
    /// sides, and the total would be nothing from then on.
    #[tokio::test]
    async fn a_huge_entry_and_its_reversal_leave_the_total_alone() {
        let dir = Scratch::new("huge");
        let hub = dir.hub();
        spend(&hub, Area::Payroll, 80).await.expect("within budget");
        let huge = spent(Area::Shop, u64::MAX).expect("valid");
        let undone = Event::new("SpendingReversed", huge.data().clone())
            .expect("valid")
            .with_tags(huge.tags().clone());
        EventStore::append(&hub, &[huge, undone], None)
            .await
            .expect("it lands");
        let refused = spend(&hub, Area::Shop, 50).await;
        assert!(
            matches!(refused, Err(BudgetError::OverBudget { known: 80, .. })),
            "{refused:?}"
        );
    }

    /// A parked push is not a failed sync, and a file that can't be written is.
    #[tokio::test]
    async fn a_failure_while_the_push_is_parked_is_still_reported() {
        let dir = Scratch::new("locked");
        let hub = dir.hub();
        let mut shop = dir.shop(&hub);
        let mut till = dir.till(&shop);
        let hidden = spent(Area::Payroll, 1).expect("valid");
        EventStore::append(till.store(), &[hidden], None)
            .await
            .expect("a device's own log takes anything");
        till.sync().await.expect("a parked push");
        spend(&hub, Area::Shop, 2).await.expect("within budget");
        shop.feed().await.expect("fed");

        let other = rusqlite::Connection::open(dir.0.join("till.db")).expect("a second handle");
        other
            .execute_batch("BEGIN IMMEDIATE")
            .expect("the write lock");
        let failed = till.sync().await.expect_err("the 2 cannot land");
        assert!(matches!(failed, PartError::Sync(_)), "{failed:?}");
        drop(other);
        till.sync().await.expect("the lock is gone");
        assert_eq!(ids(till.store()).await.len(), 2);
    }

    /// Another device, trusted with both areas, decided a shop purchase against
    /// the payroll. Its event is the shop's to see. What it looked at is not.
    #[tokio::test]
    async fn a_guard_that_names_hidden_history_does_not_travel() {
        let dir = Scratch::new("guard");
        let hub = dir.hub();
        let hidden: Tags = [area_tag(Area::Payroll).expect("valid")]
            .into_iter()
            .collect();
        let looked_at = AppendCondition::new(Query::from_item(
            QueryItem::tagged(hidden).expect("a valid item"),
        ));
        let bought = [ReplicatedEvent::new(
            EventId::new(StoreId::from_bytes([7; 16]), SequencePosition::FIRST),
            RecordedAt::from_millis(0),
            spent(Area::Shop, 9).expect("valid"),
        )];
        IngestStore::ingest(
            &hub,
            &[IngestGroup::new(&bought, &[]).with_guard(Some(&looked_at))],
        )
        .await
        .expect("it lands");

        let view = Slice::new(hub.clone(), area_tag(Area::Shop).expect("valid"));
        let whole = WriteGroupStore::read_groups(&hub, None, NonZeroUsize::MAX)
            .await
            .expect("a page");
        let shown = WriteGroupStore::read_groups(&view, None, NonZeroUsize::MAX)
            .await
            .expect("a page");
        let guards = |page: GroupPage| -> Vec<bool> {
            let groups = page.groups.iter();
            groups.map(|group| group.guard().is_some()).collect()
        };
        assert_eq!(guards(whole), [true]);
        assert_eq!(guards(shown), [false]);
    }

    /// An edge takes an empty page for the end of the log, so a view that handed
    /// over a page with nothing of the shop's in it would end there.
    #[tokio::test]
    async fn a_slice_reads_on_past_pages_that_hold_nothing_of_its_own() {
        let dir = Scratch::new("far-apart");
        let hub = dir.hub();
        for _ in 0..40 {
            let wages = vec![spent(Area::Payroll, 0).expect("valid"); 10];
            EventStore::append(&hub, &wages, None)
                .await
                .expect("it lands");
        }
        spend(&hub, Area::Shop, 1).await.expect("within budget");

        let page = NonZeroUsize::new(100).expect("not zero");
        let first = WriteGroupStore::read_groups(&hub, None, page)
            .await
            .expect("a page");
        assert!(first.groups.len() < 40, "the wages fill more than one page");
        let mut shop = dir.shop(&hub);
        shop.feed().await.expect("fed");
        assert_eq!(ids(shop.store()).await.len(), 1);
        let view = Slice::new(hub, area_tag(Area::Shop).expect("valid"));
        let shown = WriteGroupStore::read_groups(&view, None, page)
            .await
            .expect("a page");
        assert_eq!(shown.groups.len(), 1);
    }

    #[tokio::test]
    async fn a_recent_window_leaves_out_what_came_before_it() {
        let dir = Scratch::new("recent");
        let hub = dir.hub();
        let old = spend(&hub, Area::Shop, 1).await.expect("within budget");
        spend(&hub, Area::Shop, 2).await.expect("within budget");
        let file = dir.0.join("recent.db");
        let mut recent =
            SliceStore::open(&file, &hub, Area::Shop, Some(old)).expect("a slice store");
        let mut phone = dir.till(&recent);
        recent.feed().await.expect("fed");
        phone.sync().await.expect("synced");
        let known = total_in(phone.store(), Some(Area::Shop)).await;
        assert_eq!(
            known.expect("a total"),
            2,
            "a window's total, not the total"
        );

        spend(&hub, Area::Shop, 4).await.expect("within budget");
        recent.feed().await.expect("fed");
        phone.sync().await.expect("synced");
        assert_eq!(ids(phone.store()).await.len(), 2);
    }

    #[tokio::test]
    async fn when_access_ends_the_edge_stops_and_the_file_keeps_what_it_had() {
        let dir = Scratch::new("ended");
        let hub = dir.hub();
        spend(&hub, Area::Shop, 1).await.expect("within budget");
        let mut shop = dir.shop(&hub);
        let mut till = dir.till(&shop);
        shop.feed().await.expect("fed");
        till.sync().await.expect("synced");
        till.close_the_door();
        till.sync().await.expect_err("no access");
        let state = till.state();
        assert!(
            matches!(state, EdgeState::Stopped(StopCause::Failure(_))),
            "{state:?}"
        );
        assert_eq!(ids(till.store()).await.len(), 1);
    }

    /// Enough writes that the hub's edge reads and pushes them in many pages.
    #[tokio::test]
    async fn a_slice_store_gets_its_whole_half_of_a_longer_log() {
        let dir = Scratch::new("sizes");
        let sizes = storage(&dir.0, 100).await.expect("measured");
        assert_eq!((sizes.hub_events, sizes.slice_events), (2_000, 1_000));
        assert!(sizes.slice_bytes < sizes.hub_bytes, "{sizes:?}");
    }

    #[tokio::test]
    async fn the_program_tells_what_happened() {
        let dir = Scratch::new("told");
        let mut out = Vec::new();
        tell(&dir.0, &mut out).await.expect("the whole story");
        let told = String::from_utf8(out).expect("text");
        for said in [
            "holds 5 events, and 77 of the budget",
            "slice store and holds 2 events.",
            "first purchase, and holds 1.",
            "stays at 77. The till hears, and knows of 15 again.",
            "The push is refused",
            "and knows of 17.",
            "with 18 spent here already",
            "Its edge stops.",
        ] {
            assert!(told.contains(said), "`{said}` is missing from:\n{told}");
        }
    }
}
