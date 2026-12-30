use happenstance_core::{Query, QueryItem, Tag};

use super::{Window, page_statements};
use crate::event_store::{
    CloudflareEventStore, MAX_WRAPPER_BINDINGS, STAMPED, WORKERD_BOUND_PARAMETERS,
};
use crate::namespace::Tables;
use crate::query_sql::{Arm, chunks};
use crate::sql_storage::SqlValue;

const FORWARDS: Window = Window {
    lo: 3,
    hi: 9,
    limit: 4,
    backwards: false,
};

const BACKWARDS: Window = Window {
    backwards: true,
    ..FORWARDS
};

fn item(types: &[&str], tags: &[&str]) -> QueryItem {
    let tags = tags
        .iter()
        .map(|tag| Tag::new(*tag).expect("the fixture's tags are well formed"))
        .collect();
    QueryItem::new(types.iter().copied(), tags).expect("the fixture's item constrains something")
}

/// One item of every shape the public builders reach.
fn shapes() -> [QueryItem; 5] {
    [
        item(&["A", "B"], &[]),
        item(&[], &["a:1"]),
        item(&["A"], &["a:1"]),
        item(&[], &["a:1", "b:2"]),
        item(&["A"], &["a:1", "b:2", "c:3"]),
    ]
}

/// The renderer binds exactly what the partition priced, one per `?`. An
/// undercount is a statement `workerd` refuses past a width no test built.
#[test]
fn a_page_arm_binds_exactly_its_price() {
    for window in [FORWARDS, BACKWARDS] {
        let everything = std::iter::once(Arm::Everything);
        let items = shapes();
        for arm in everything.chain(items.iter().map(Arm::of)) {
            let shape = format!("{arm:?}");
            let price = arm.page_parameters();
            let mut bindings = Vec::new();
            let sql = arm.render_page(&Tables::UNPREFIXED, window, &mut bindings);
            assert_eq!(bindings.len(), price, "{shape}");
            assert_eq!(sql.matches('?').count(), price, "{shape}: {sql}");
        }
    }
}

/// Every arm filters out rows that are not events *before* a limit can count
/// them. The wrong implementation filters outside: a page holding one such row
/// comes back short, and the stream takes a short page for the last one.
#[test]
fn every_page_arm_carries_the_stamp_and_the_window() {
    for item in shapes() {
        let mut bindings = Vec::new();
        let sql = Arm::of(&item).render_page(&Tables::UNPREFIXED, FORWARDS, &mut bindings);
        assert!(sql.contains(STAMPED), "{sql}");
        for end in [FORWARDS.lo, FORWARDS.hi] {
            assert!(bindings.contains(&SqlValue::Integer(end)), "{sql}");
        }
    }
}

/// A page of everything is a walk of `event`, with no membership test to build.
#[test]
fn a_page_of_everything_is_one_walk() {
    let plan = page_statements(&Tables::UNPREFIXED, &Query::all(), 5, 90, BACKWARDS);
    let [(sql, bindings)] = plan.as_slice() else {
        panic!("one statement: {plan:?}");
    };
    assert!(!sql.contains(" IN ("), "{sql}");
    assert!(sql.ends_with("ORDER BY position DESC LIMIT ?"), "{sql}");
    assert_eq!(bindings, &[3, 9, 4].map(SqlValue::Integer));
}

/// `planned_statement_count` is published as the number of statements in a page
/// and in a guard, and counts neither: it counts an unanchored guard. All three
/// must therefore cut a query at the same places.
#[test]
fn a_page_and_a_guard_are_cut_where_the_published_count_says() {
    let widest = item(&["A"], &["a:1", "b:2"]);
    for items in [1, 4, 5, 6, 10, 11, 128] {
        for shape in shapes().into_iter().chain([widest.clone()]) {
            let query = Query::from_items(std::iter::repeat_n(shape, items))
                .expect("a non-empty item list");
            let published = CloudflareEventStore::planned_statement_count(&query);
            let arms = CloudflareEventStore::MAX_QUERY_ARMS_PER_STATEMENT;
            let parameters = CloudflareEventStore::MAX_QUERY_PARAMETERS_PER_STATEMENT;
            let page = page_statements(&Tables::UNPREFIXED, &query, arms, parameters, FORWARDS);
            let guard = chunks(&Tables::UNPREFIXED, &query, arms, parameters, Some(7));
            assert_eq!(page.len(), published, "{items} items");
            assert_eq!(guard.len(), published, "{items} items");
            for (sql, bindings) in page {
                assert_eq!(sql.matches('?').count(), bindings.len());
                assert!(bindings.len() <= WORKERD_BOUND_PARAMETERS);
            }
            for (_, bindings) in guard {
                assert!(bindings.len() + MAX_WRAPPER_BINDINGS <= WORKERD_BOUND_PARAMETERS);
            }
        }
    }
}

/// The parameter axis cuts a page too, though no shipped width reaches it: at a
/// budget one short of two arms, each arm is a statement of its own.
#[test]
fn a_page_is_partitioned_on_its_own_price() {
    let query = Query::from_items([item(&[], &["a:1"]), item(&[], &["b:2"])])
        .expect("a non-empty item list");
    let statements =
        |budget| page_statements(&Tables::UNPREFIXED, &query, 5, budget, FORWARDS).len();
    assert_eq!(statements(6), 1);
    assert_eq!(statements(5), 2);
}
