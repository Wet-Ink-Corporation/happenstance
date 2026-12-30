//! Paged reads and anchored guards, held to the contract's own matcher and to
//! the plan that makes them cheap (#553, #554).
//!
//! The arms here are not the ones the guard renders, so "the right rows" is
//! worth proving on its own: every shape of item, in both directions, over a log
//! with rows in it that are not events. The oracle is
//! [`Query::matches`](happenstance_core::Query::matches), which shares no SQL
//! with the code under test.
//!
//! What a statement *costs* is a planner's choice. `harness/workerd`'s
//! `read-cost` target counts it on the runtime that bills for it; the last test
//! here reads the plan, so that the gate, which does not run `workerd`, still
//! fails when an arm stops being bounded.

use happenstance_core::{
    AppendCondition, AppendError, Event, EventStore, EventType, Query, QueryItem, ReadOptions,
    SequencePosition, Tag, Tags, collect,
};
use wasm_bindgen_test::wasm_bindgen_test;

use crate::event_store::{page_window, render_read};
use crate::host::durable_object;
use crate::namespace::Tables;
use crate::query_sql::chunks;
use crate::sql_storage::{SqlStorage, SqlValue};
use crate::{CloudflareEventStore, event_store::STAMPED};

/// How many rows the log holds, events and refuse together.
const ROWS: u64 = 60;

fn at(position: u64) -> SequencePosition {
    SequencePosition::new(position).expect("a test position is non-zero")
}

fn tag_set(tags: &[&str]) -> Tags {
    tags.iter()
        .map(|tag| Tag::new(*tag).expect("a valid tag"))
        .collect()
}

fn item(types: &[&str], tags: &[&str]) -> QueryItem {
    QueryItem::new(types.iter().copied(), tag_set(tags)).expect("a constrained item")
}

fn of(items: impl IntoIterator<Item = QueryItem>) -> Query {
    Query::from_items(items).expect("a non-empty item list")
}

/// What the row at `position` holds: its type and its tags.
fn row(position: u64) -> (&'static str, Vec<&'static str>) {
    let event_type =
        ["A", "B", "C"][usize::from(position % 3 == 1) + usize::from(position.is_multiple_of(7))];
    let mut tags = vec!["a:all"];
    if position.is_multiple_of(2) {
        tags.push("b:half");
    }
    if position.is_multiple_of(13) {
        tags.push("z:rare");
    }
    (event_type, tags)
}

/// Whether the row at `position` is refuse: written, tagged, never stamped. In
/// runs of three, so that whole small pages are refuse and nothing else.
const fn is_refuse(position: u64) -> bool {
    position % 10 >= 7
}

/// A log of [`ROWS`] rows, written as rows so that refuse can sit anywhere in
/// it, `event_tag` rows included. An append refused part-way through its batch
/// and then failing its own clean-up leaves exactly that.
fn seeded(page_size: usize) -> (SqlStorage, CloudflareEventStore) {
    let sql = durable_object();
    let store = CloudflareEventStore::new(sql.clone()).with_page_size(page_size);
    store.migrate().expect("the schema applies");
    let run = |statement: &str, bindings: &[SqlValue]| {
        sql.exec(statement, bindings).expect("the row is written");
    };
    let text = |value: &str| SqlValue::Text(value.to_owned());
    for position in 1..=ROWS {
        let (event_type, tags) = row(position);
        let key = SqlValue::Integer(i64::try_from(position).expect("a small position"));
        let origin = if is_refuse(position) {
            SqlValue::Null
        } else {
            key.clone()
        };
        run(
            "INSERT INTO event (position, event_type, data, tags, origin_store, \
             origin_position, recorded_at) VALUES (?, ?, x'00', ?, zeroblob(16), ?, 0)",
            &[
                key.clone(),
                text(event_type),
                SqlValue::Blob(tags.join("\u{1f}").into_bytes()),
                origin,
            ],
        );
        for tag in tags {
            run(
                "INSERT INTO event_tag (tag, position, event_type) VALUES (?, ?, ?)",
                &[text(tag), key.clone(), text(event_type)],
            );
        }
    }
    (sql, store)
}

/// The positions `query` should answer under `options`, by the contract's own
/// matcher over the rows that are events.
fn expected(query: &Query, options: ReadOptions) -> Vec<u64> {
    let (low, high) = if options.backwards {
        (options.to, options.from)
    } else {
        (options.from, options.to)
    };
    let mut positions: Vec<u64> = (1..=ROWS)
        .filter(|position| !is_refuse(*position))
        .filter(|position| low.is_none_or(|low| *position >= low.get()))
        .filter(|position| high.is_none_or(|high| *position <= high.get()))
        .filter(|position| {
            let (event_type, tags) = row(*position);
            let event_type = EventType::new(event_type).expect("a valid type");
            query.matches(&event_type, &tag_set(&tags))
        })
        .collect();
    if options.backwards {
        positions.reverse();
    }
    positions.truncate(options.limit.unwrap_or(usize::MAX));
    positions
}

/// Every shape of arm, alone and together, and a plan of two statements.
fn queries() -> Vec<Query> {
    let shapes = [
        item(&["A"], &[]),
        item(&["A", "C"], &[]),
        item(&["A", "B", "C"], &[]),
        item(&[], &["b:half"]),
        item(&["B"], &["a:all"]),
        item(&[], &["a:all", "b:half"]),
        item(&[], &["a:all", "z:rare"]),
        item(&["A"], &["a:all", "b:half", "z:rare"]),
        item(&["B", "C"], &["a:all", "b:half"]),
        item(&["Absent"], &[]),
        item(&[], &["a:all", "q:absent"]),
    ];
    let mut queries: Vec<Query> = shapes.iter().cloned().map(Query::from_item).collect();
    queries.push(Query::all());
    queries.push(of([
        item(&["C"], &[]),
        item(&[], &["z:rare"]),
        item(&[], &["a:all", "b:half"]),
    ]));
    // One arm that matches nothing beside one that matches often, and two that
    // match so rarely that a page is several strides.
    queries.push(of([
        item(&[], &["b:half", "q:absent"]),
        item(&[], &["a:all"]),
    ]));
    queries.push(of([
        item(&["A"], &["z:rare"]),
        item(&[], &["b:half", "z:rare"]),
    ]));
    // More items than one statement carries, so pages are merged as well.
    queries.push(of(shapes));
    queries
}

/// The windows every query is read through, in one direction.
fn windows() -> [ReadOptions; 6] {
    let all = ReadOptions::new();
    [
        all,
        all.limit(5),
        all.from(at(20)),
        all.to(at(41)),
        all.from(at(18)).to(at(44)).limit(9),
        // Reversed under `backwards`, where `from` is the upper bound: each
        // direction gets one empty window and one full one.
        all.from(at(44)).to(at(18)),
    ]
}

/// A paged read is the matcher's answer, whatever the shape, direction, bounds
/// and page size, over a log with refuse in it.
///
/// Four wrong implementations fail here. A page limited before the refuse is
/// filtered out comes back short, and the read ends early: that is the known gap
/// in #553's own sketch. A seed chosen with the wrong end of the probe loses
/// nothing but time, and one tested against an unaliased `position` yields
/// events missing a tag. A type limited without the page's direction yields the
/// oldest rows of a read that asked for the newest. And a page handed over at the
/// end of a stride rather than of the log ends the read there.
#[wasm_bindgen_test]
async fn a_paged_read_answers_what_the_matcher_answers() {
    for page_size in [1, 3, 128] {
        let (_sql, store) = seeded(page_size);
        for query in queries() {
            for options in windows() {
                for options in [options, options.backwards()] {
                    let read = collect(store.read(&query, options))
                        .await
                        .expect("every row decodes");
                    let read: Vec<u64> = read.iter().map(|event| event.position.get()).collect();
                    assert_eq!(
                        read,
                        expected(&query, options),
                        "{query:?} under {options:?}, {page_size} rows a page"
                    );
                }
            }
        }
    }
}

/// A guard answers from the same matcher: violated exactly when a matching event
/// sits above its boundary, and by the highest one.
#[wasm_bindgen_test]
async fn a_guard_is_violated_by_the_highest_match_above_its_boundary() {
    let (_sql, store) = seeded(128);
    for query in queries() {
        let matches = expected(&query, ReadOptions::new().backwards());
        for after in [None, Some(1), Some(25), Some(39), Some(55), Some(ROWS)] {
            let condition = AppendCondition::new(query.clone());
            let condition = match after {
                Some(after) => condition.after_every_guard(at(after)),
                None => condition,
            };
            let highest = matches
                .first()
                .copied()
                .filter(|highest| *highest > after.unwrap_or(0));
            // `evaluate` rather than an append: one that landed would change the
            // log the next case reads.
            let found = store
                .evaluate(&condition)
                .expect("the guard is answered")
                .map(SequencePosition::get);
            assert_eq!(found, highest, "{query:?} after {after:?}");
        }
    }
    // And the port reports it.
    let condition = AppendCondition::new(Query::all());
    let event = Event::new("Guarded", &b""[..]).expect("a valid event type");
    let refused = store.append(&[event], Some(&condition)).await;
    assert!(matches!(refused, Err(AppendError::ConditionViolated(_))));
}

/// The plan of `statement`, one line per step.
fn plan_of(sql: &SqlStorage, statement: &str, bindings: &[SqlValue]) -> Vec<String> {
    let mut cursor = sql
        .exec(&format!("EXPLAIN QUERY PLAN {statement}"), bindings)
        .expect("the plan is available");
    let mut out = Vec::new();
    while let Some(row) = cursor.next_row() {
        match row.expect("the plan row decodes").values() {
            [_, _, _, SqlValue::Text(detail)] => out.push(detail.clone()),
            other => panic!("not a plan row: {other:?}"),
        }
    }
    out
}

/// Every step that reads the log is a point seek or is bounded by position.
///
/// `SCAN` walks a table; a `SEARCH` on a tag or a type alone walks its whole
/// history. Both were in the plans before #553 and #554, once per page and once
/// per guard. `json_each` is scanned by design: it is the item's own list.
#[wasm_bindgen_test]
fn no_step_of_a_page_or_an_anchored_guard_is_unbounded() {
    let (sql, _store) = seeded(128);
    let options = ReadOptions::new();
    for query in queries() {
        let pages = [options, options.backwards()]
            .into_iter()
            .flat_map(|options| {
                let window = page_window(options, at(ROWS), Some(at(30)), 8);
                render_read(&Tables::UNPREFIXED, &query, window)
            });
        let guards = chunks(&Tables::UNPREFIXED, &query, 5, 90, Some(30));
        for (statement, bindings) in pages.chain(guards) {
            let plan = plan_of(&sql, &statement, &bindings);
            for step in &plan {
                let unbounded = if step.starts_with("SEARCH") {
                    !["position>", "position=?", "rowid>", "rowid=?"]
                        .iter()
                        .any(|bound| step.contains(bound))
                } else {
                    step.starts_with("SCAN") && !step.contains("VIRTUAL TABLE")
                };
                assert!(!unbounded, "`{step}` in\n{}\n{statement}", plan.join("\n"));
            }
        }
    }
}

/// Two arms are merged, and neither tag arm is sorted: a sort would read all of
/// both before the page's limit could stop either.
#[wasm_bindgen_test]
fn a_page_of_two_tags_is_merged_and_not_sorted() {
    let (sql, _store) = seeded(128);
    let query = of([item(&[], &["a:all"]), item(&["A"], &["b:half"])]);
    let options = ReadOptions::new();
    for options in [options, options.backwards()] {
        let window = page_window(options, at(ROWS), None, 8);
        assert_eq!(window.backwards, options.backwards);
        for (statement, bindings) in render_read(&Tables::UNPREFIXED, &query, window) {
            assert!(statement.contains(STAMPED));
            let plan = plan_of(&sql, &statement, &bindings).join("\n");
            assert!(plan.contains("MERGE (UNION)"), "{plan}");
            assert!(!plan.contains("TEMP B-TREE"), "{plan}");
        }
    }
}
