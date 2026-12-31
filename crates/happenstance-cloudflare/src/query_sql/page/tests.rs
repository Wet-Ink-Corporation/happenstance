use happenstance_core::{Query, QueryItem, Tag};

use super::{Strides, Window, page_statements};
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

/// `planned_statement_count` is published as the number of statements it takes to
/// ask a query once, and counts an unanchored guard. A page and an anchored
/// guard must therefore be cut at the same places.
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
            let arms: usize = query
                .items()
                .into_iter()
                .flatten()
                .map(|item| Arm::of(item).page_parameters())
                .sum();
            let bound: usize = page.iter().map(|(_, bindings)| bindings.len()).sum();
            assert_eq!(
                bound,
                arms + page.len() * MAX_WRAPPER_BINDINGS,
                "a page binds its arms and the wrapper's published share, no more"
            );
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

/// Strides cover the window once, in read order, whatever its ends. A gap is
/// events the read never yields; an overlap is events it yields twice.
#[test]
fn strides_cover_the_window_exactly_once() {
    let query = Query::from_items([item(&["A"], &["a:1"]), item(&[], &["b:2"])])
        .expect("a non-empty item list");
    for backwards in [false, true] {
        for (lo, hi) in [(1, 1), (1, 100), (7, 53), (-20, 100), (9, 4)] {
            let window = Window {
                lo,
                hi,
                limit: 4,
                backwards,
            };
            for page_size in [1, 3, 128] {
                let strides = Strides::of(&query, page_size).expect("a tag with a type searches");
                let parts: Vec<Window> = strides.windows(window).collect();
                let covered: Vec<i64> = parts
                    .iter()
                    .flat_map(|part| {
                        let positions = part.lo..=part.hi;
                        if backwards {
                            positions.rev().collect::<Vec<_>>()
                        } else {
                            positions.collect()
                        }
                    })
                    .collect();
                let expected: Vec<i64> = if backwards {
                    (lo..=hi).rev().collect()
                } else {
                    (lo..=hi).collect()
                };
                assert_eq!(covered, expected, "{window:?} at {page_size}: {parts:?}");
                assert!(parts.len() <= 8, "strides double: {parts:?}");
            }
        }
    }
}

/// An unbounded window reaches its ceiling in a few strides, not in one per
/// position below the first event.
#[test]
fn strides_start_where_events_do() {
    let query = Query::from_items([item(&["A"], &["a:1"]), item(&[], &["b:2"])])
        .expect("a non-empty item list");
    let strides = Strides::of(&query, 128).expect("a tag with a type searches");
    for backwards in [false, true] {
        let window = Window {
            lo: i64::MIN,
            hi: 1_000_000,
            limit: 128,
            backwards,
        };
        assert!(strides.windows(window).count() <= 12);
    }
}

/// The next page starts from twice what this one covered, in either direction,
/// and never from less than the first did.
#[test]
fn a_page_sizes_the_next_ones_stride() {
    let query = Query::from_items([item(&["A"], &["a:1"]), item(&[], &["b:2"])])
        .expect("a non-empty item list");
    let first = |window: Window, last| {
        let mut strides = Strides::of(&query, 1).expect("a tag with a type searches");
        strides.learn(window, last);
        let part = strides.windows(window).next().expect("a first stride");
        part.hi - part.lo + 1
    };
    let forwards = Window {
        lo: 101,
        hi: 1_000,
        limit: 1,
        backwards: false,
    };
    let backwards = Window {
        backwards: true,
        ..forwards
    };
    assert_eq!(first(forwards, 150), 100);
    assert_eq!(first(backwards, 951), 100);
    assert_eq!(first(forwards, 101), 4);
    assert_eq!(first(backwards, 1_000), 4);
}

/// Only a query that could search the log for one arm while another fills the
/// page is strided. Everything else is one plan a page.
#[test]
fn only_a_searching_arm_beside_another_is_strided() {
    let strided = |items: Vec<QueryItem>| {
        let query = Query::from_items(items).expect("a non-empty item list");
        Strides::of(&query, 128).is_some()
    };
    let [types, tag, tagged_type, tags, tagged_types] = shapes();
    for alone in shapes() {
        assert!(!strided(vec![alone]));
    }
    assert!(!strided(vec![types.clone(), tag.clone()]));
    assert!(strided(vec![types.clone(), tags]));
    assert!(strided(vec![tagged_type, tag]));
    assert!(strided(vec![types, tagged_types]));
    assert_eq!(Strides::of(&Query::all(), 128), None);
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
