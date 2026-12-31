use happenstance_core::{Query, QueryItem, Tag};

use super::{Strides, Window};

fn item(types: &[&str], tags: &[&str]) -> QueryItem {
    let tags = tags
        .iter()
        .map(|tag| Tag::new(*tag).expect("a valid tag"))
        .collect();
    QueryItem::new(types.iter().copied(), tags).expect("a constrained item")
}

fn of(items: impl IntoIterator<Item = QueryItem>) -> Query {
    Query::from_items(items).expect("a non-empty item list")
}

fn window(lo: i64, hi: i64, backwards: bool) -> Window {
    Window {
        lo,
        hi,
        budget: 4,
        backwards,
    }
}

/// The positions of `window`, in read order.
fn positions(window: Window) -> Vec<i64> {
    let ascending = window.lo..=window.hi;
    if window.backwards {
        ascending.rev().collect()
    } else {
        ascending.collect()
    }
}

/// The strides that follow a page which covered `covered` positions.
fn after_covering(covered: i64) -> Strides {
    let mut strides = Strides::of(&of([item(&["A"], &["a"]), item(&[], &["b"])]), None)
        .expect("a searching item");
    strides.learn(window(1, i64::MAX, false), covered);
    strides
}

/// Strides cover the window once, in read order, whatever its ends. A gap is
/// events the read never yields; an overlap is events it yields twice.
#[test]
fn strides_cover_the_window_exactly_once() {
    for backwards in [false, true] {
        for (lo, hi) in [(0, 0), (0, 100), (7, 53), (9, 4)] {
            for covered in [1, 3, 50, 1_000, i64::MAX] {
                let window = window(lo, hi, backwards);
                let strides = Some(after_covering(covered));
                let parts: Vec<Window> = Strides::windows_of(strides, window).collect();
                let seen: Vec<i64> = parts.iter().copied().flat_map(positions).collect();
                assert_eq!(seen, positions(window), "{parts:?}");
                assert!(parts.len() <= 6, "strides double: {parts:?}");
            }
        }
    }
}

/// Without a limit the first page is one plan over the whole window, so a query
/// answered in one page costs what it did before there were strides. With one,
/// the caller may be resuming a batch at a time, and it is strided at once.
#[test]
fn the_first_page_is_strided_only_under_a_limit() {
    let query = of([item(&["A"], &["a"]), item(&[], &["b"])]);
    let window = window(0, 1_000_000, true);
    let first_page = |limit| {
        let strides = Strides::of(&query, limit);
        assert!(strides.is_some(), "a searching item");
        Strides::windows_of(strides, window).collect::<Vec<Window>>()
    };
    let whole = first_page(None);
    let [only] = whole.as_slice() else {
        panic!("one plan: {whole:?}");
    };
    assert_eq!((only.lo, only.hi), (0, 1_000_000));
    let limited = first_page(Some(10));
    let first = limited.first().expect("a first stride");
    assert_eq!(first.hi - first.lo + 1, 1_024);
}

/// The next page starts from twice what this one covered, in either direction.
#[test]
fn a_page_sizes_the_next_ones_stride() {
    for (backwards, last) in [(false, 150), (true, 951)] {
        let window = window(101, 1_000, backwards);
        let mut strides = after_covering(1);
        strides.learn(window, last);
        let first = Strides::windows_of(Some(strides), window)
            .next()
            .expect("a first stride");
        assert_eq!(first.hi - first.lo + 1, 100);
    }
}

/// Only a query that could waste a walk is strided: an item an index cannot
/// answer in position order, beside another.
#[test]
fn only_a_wasteful_item_beside_another_is_strided() {
    let strided = |items: Vec<QueryItem>| Strides::of(&of(items), Some(1)).is_some();
    let plain = [item(&["A"], &[]), item(&[], &["a"])];
    let wasteful = [
        item(&["A", "B"], &[]),
        item(&["A"], &["a"]),
        item(&[], &["a", "b"]),
    ];
    assert!(!strided(plain.to_vec()));
    for item in wasteful {
        assert!(!strided(vec![item.clone()]), "{item:?} alone");
        let mut beside = plain.to_vec();
        beside.push(item.clone());
        assert!(strided(beside), "{item:?}");
    }
    assert_eq!(Strides::of(&Query::all(), Some(1)), None);
}
