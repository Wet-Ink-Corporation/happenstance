//! What a whole read costs, counted in SQLite's own instructions, and that the
//! strides which keep it down lose nothing (#647).
//!
//! No conformance rule can see a cost: a read that does the square of the work
//! answers correctly. A duration would be noise in a gate, so the count is of
//! virtual machine instructions, through the progress handler. It is exact and
//! repeats, and it covers every statement the read runs.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use happenstance_core::{EventType, Query, QueryItem, ReadOptions, SequencePosition, Tag, Tags};

use super::{cursor_under, resident};
use crate::event_store::{PAGE_CONNECTION_ACQUISITIONS, PAGE_SIZE, SqliteEventStore};
use crate::query_sql::Window;

/// How many instructions pass between two calls of the counting handler.
const STEPS_PER_TICK: i32 = 100;

/// What the event at `position` holds: its type and its tags.
///
/// `b:half` and `o:odd` never meet, and neither do `b:half` and `Odd`, though
/// each is on half the log: an item naming such a pair searches and finds
/// nothing. `z:rare` is on every 700th event, more than a page apart, and
/// `e:early` on the first thousand, about two pages.
fn row(position: i64) -> (&'static str, Vec<&'static str>) {
    let odd = position % 2 == 1;
    let mut tags = vec!["a:all", if odd { "o:odd" } else { "b:half" }];
    if position % 700 == 0 {
        tags.push("z:rare");
    }
    if position <= 1_000 {
        tags.push("e:early");
    }
    (if odd { "Odd" } else { "Even" }, tags)
}

/// A log of `events` rows, each with `data` bytes of payload.
///
/// Written as rows, because a log long enough to tell a line from a square takes
/// far longer to append than to read.
fn seeded(events: i64, data: i64) -> SqliteEventStore {
    let store = SqliteEventStore::open_in_memory().expect("an in-memory store");
    {
        let mut connection = store.connection.lock().expect("an unpoisoned lock");
        let transaction = connection.transaction().expect("a transaction");
        {
            let mut event = transaction
                .prepare(
                    "INSERT INTO event (position, event_type, data, tags, origin_store, \
                     origin_position, recorded_at) \
                     VALUES (?1, ?2, zeroblob(?3), x'1f', zeroblob(16), ?1, 0)",
                )
                .expect("the statement prepares");
            let mut tagged = transaction
                .prepare("INSERT INTO event_tag (tag, position, event_type) VALUES (?, ?, ?)")
                .expect("the statement prepares");
            for position in 1..=events {
                let (event_type, tags) = row(position);
                event
                    .execute(rusqlite::params![position, event_type, data])
                    .expect("the event is written");
                for tag in tags {
                    tagged
                        .execute(rusqlite::params![tag, position, event_type])
                        .expect("the tag is written");
                }
            }
        }
        transaction
            .execute(
                "INSERT INTO tag_cardinality (tag, events) \
                 SELECT tag, count(*) FROM event_tag GROUP BY tag",
                [],
            )
            .expect("the counts are written");
        transaction.commit().expect("the log is written");
    }
    store
}

fn item(types: &[&str], tags: &[&str]) -> QueryItem {
    let tags: Tags = tags
        .iter()
        .map(|tag| Tag::new(*tag).expect("a valid tag"))
        .collect();
    QueryItem::new(types.iter().copied(), tags).expect("a constrained item")
}

/// More items than one statement takes, so that every stride asks two: items that
/// search in the first, and one that fills pages in the second.
fn wide() -> Vec<QueryItem> {
    let mut items = vec![item(&["Odd"], &["b:half"]), item(&["Even"], &["z:rare"])];
    items.extend(
        (0..SqliteEventStore::MAX_QUERY_ARMS_PER_STATEMENT)
            .map(|absent| item(&[], &[format!("absent:{absent}").as_str()])),
    );
    items.push(item(&[], &["a:all"]));
    items
}

/// Every shape of item that has to work for its next row, beside one that fills
/// pages, and the shapes that never do.
fn queries() -> Vec<Query> {
    let busy = || item(&[], &["a:all"]);
    let several = [
        vec![item(&["Odd"], &["b:half"]), busy()],
        vec![item(&[], &["b:half", "o:odd"]), busy()],
        vec![item(&[], &["a:all", "z:rare"]), item(&["Odd"], &[])],
        vec![item(&["Even", "Odd"], &[]), busy()],
        vec![item(&["Even", "Odd"], &[]), item(&["Absent", "Odd"], &[])],
        vec![item(&["Odd"], &[]), busy()],
        // Dense and then sparse, so that forwards the second page is short of
        // its first stride and fills over several.
        vec![item(&["Even"], &["z:rare"]), item(&[], &["e:early"])],
        wide(),
        vec![item(&["Even", "Odd"], &[])],
        vec![item(&["Odd"], &["a:all"])],
        vec![busy()],
    ];
    std::iter::once(Query::all())
        .chain(
            several
                .into_iter()
                .map(|items| Query::from_items(items).expect("a non-empty item list")),
        )
        .collect()
}

/// A way of reading everything a query matches. It answers how much that was.
type Reader = fn(&SqliteEventStore, &Query) -> usize;

/// A whole log read as a caller catching up does: a batch at a time, each a new
/// read that resumes past the last event of the one before.
fn read_in_batches(store: &SqliteEventStore, query: &Query) -> usize {
    const BATCH: usize = 500;
    let mut options = ReadOptions::new().limit(BATCH);
    let mut total = 0;
    loop {
        let batch = read(store, query, options);
        total += batch.len();
        let Some(last) = batch.last().filter(|_| batch.len() == BATCH) else {
            return total;
        };
        let next = u64::try_from(last + 1).expect("a small position");
        options = options.from(SequencePosition::new(next).expect("a non-zero position"));
    }
}

/// Every page of a read: the positions it yielded, in the order it did.
fn read(store: &SqliteEventStore, query: &Query, options: ReadOptions) -> Vec<i64> {
    let mut cursor = cursor_under(store, query, options);
    let mut positions = Vec::new();
    while !cursor.finished {
        let page = cursor.fetch_page().expect("the page is read");
        assert!(page.exhausted || !page.rows.is_empty(), "a page to resume");
        positions.extend(
            page.rows
                .iter()
                .map(|event| i64::try_from(event.position.get()).expect("a small position")),
        );
        cursor.advance(&page);
    }
    positions
}

/// What `read` should answer, by the contract's own matcher.
fn expected(events: i64, query: &Query, options: ReadOptions) -> Vec<i64> {
    let bound =
        |position: SequencePosition| i64::try_from(position.get()).expect("a small position");
    let (low, high) = if options.backwards {
        (options.to, options.from)
    } else {
        (options.from, options.to)
    };
    let low = low.map_or(1, bound);
    let high = high.map_or(events, bound).min(events);
    let mut positions: Vec<i64> = (low..=high)
        .filter(|position| {
            let (event_type, tags) = row(*position);
            let tags: Tags = tags
                .into_iter()
                .map(|tag| Tag::new(tag).expect("a valid tag"))
                .collect();
            query.matches(&EventType::new(event_type).expect("a valid type"), &tags)
        })
        .collect();
    if options.backwards {
        positions.reverse();
    }
    positions.truncate(options.limit.unwrap_or(usize::MAX));
    positions
}

/// Four times the log is four times the work, whatever the query, in either
/// direction.
///
/// The wrong implementation is one plan over the rest of the log for every page.
/// The queries that pair a busy item with one that must search or sort then cost
/// between seven and ten times the work here, and nearer sixteen on a longer log.
///
/// The reader in batches rejects two more, because each of its reads is a first
/// page: striding only after that page, and sampling the ends of the log with one
/// `SELECT min(position), max(position)`, which scans it.
#[test]
fn a_whole_read_costs_in_line_with_the_log() {
    let ticks = Arc::new(AtomicU64::new(0));
    let [short, long] = [8_000, 32_000].map(|events| {
        let store = seeded(events, 1);
        let counted = Arc::clone(&ticks);
        store
            .connection
            .lock()
            .expect("an unpoisoned lock")
            .progress_handler(
                STEPS_PER_TICK,
                Some(move || {
                    counted.fetch_add(1, Ordering::Relaxed);
                    false
                }),
            )
            .expect("the handler is set");
        store
    });
    let readers: [(&str, Reader); 3] = [
        ("forwards", |store, query| {
            read(store, query, ReadOptions::new()).len()
        }),
        ("backwards", |store, query| {
            read(store, query, ReadOptions::new().backwards()).len()
        }),
        ("in batches", read_in_batches),
    ];
    for query in queries() {
        let mut counts = Vec::new();
        for (how, reader) in readers {
            let [short, long] = [&short, &long].map(|store| {
                ticks.store(0, Ordering::Relaxed);
                counts.push(reader(store, &query));
                ticks.load(Ordering::Relaxed)
            });
            assert_eq!(counts.last_chunk::<2>(), counts.first_chunk(), "{how}");
            assert!(
                long <= short * 5,
                "{how}: {short} ticks, and {long} for four times the log, of {query:?}"
            );
        }
    }
}

/// Reading in strides answers what the contract's matcher answers: every event,
/// once, in order, whatever the direction, bounds and limit.
///
/// Two wrong implementations fail here. One hands a page over at the end of a
/// stride instead of filling it, and the read ends there. The other resumes the
/// next page from the end of the stride instead of from its last row, and skips
/// what lay between.
#[test]
fn a_strided_read_answers_what_the_matcher_answers() {
    const EVENTS: i64 = 6_000;
    let at = |position| SequencePosition::new(position).expect("a non-zero position");
    let store = seeded(EVENTS, 1);
    let all = ReadOptions::new();
    for query in queries() {
        for options in [
            all,
            all.limit(PAGE_SIZE * 2 + 7),
            all.from(at(1_500)).to(at(4_321)),
            all.from(at(4_321)).to(at(1_500)),
        ] {
            for options in [options, options.backwards()] {
                assert_eq!(
                    read(&store, &query, options),
                    expected(EVENTS, &query, options),
                    "{query:?} under {options:?}"
                );
            }
        }
    }
}

/// A watermark costs a few seeks for each origin the log holds, however long the
/// log is, and answers the highest position of every one (#666).
///
/// The wrong implementation is `GROUP BY origin_store`: it reads the origin
/// index in order and never sorts, and still visits every event in it.
#[cfg(feature = "sync")]
#[test]
fn a_watermark_costs_its_origins_and_not_the_log() {
    use happenstance_core::StoreId;

    const EVENTS: i64 = 8_000;
    // The lowest and highest identities there are, and one between.
    let origins = [0x00, 0x63, 0xff].map(|byte| [byte; 16]);
    let store = seeded(EVENTS, 1);
    let ticks = Arc::new(AtomicU64::new(0));
    {
        let mut connection = store.connection.lock().expect("an unpoisoned lock");
        for (remainder, origin) in (0_i64..).zip(origins) {
            connection
                .execute(
                    "UPDATE event SET origin_store = ?1 WHERE position % 3 = ?2",
                    rusqlite::params![origin, remainder],
                )
                .expect("the origins are written");
        }
        let counted = Arc::clone(&ticks);
        connection
            .progress_handler(
                STEPS_PER_TICK,
                Some(move || {
                    counted.fetch_add(1, Ordering::Relaxed);
                    false
                }),
            )
            .expect("the handler is set");
    }

    let watermark = store.origin_watermark().expect("the watermark is read");

    let taken = ticks.load(Ordering::Relaxed);
    assert!(taken <= 5, "{taken} ticks for three origins");
    assert_eq!(watermark.len(), origins.len());
    for (highest, origin) in [7_998, 7_999, 8_000].into_iter().zip(origins) {
        // Position 7,998 leaves no remainder by three, 7,999 one, and 8,000 two.
        assert_eq!(
            watermark.get(StoreId::from_bytes(origin)),
            SequencePosition::new(highest)
        );
    }
}

/// A read answered in one page asks once, so an ordinary decision model's query
/// costs what it did before there were strides.
#[test]
fn a_read_of_one_page_asks_once() {
    let store = seeded(20_000, 1);
    let query = Query::from_items([item(&["Even"], &["z:rare"]), item(&["Absent"], &["o:odd"])])
        .expect("a non-empty item list");
    let mut cursor = cursor_under(&store, &query, ReadOptions::new());
    PAGE_CONNECTION_ACQUISITIONS.with(|taken| taken.set(0));
    let page = cursor.fetch_page().expect("the page is read");
    assert!(page.exhausted);
    assert_eq!(page.rows.len(), 28);
    // One each for the ceiling, the tags' counts and the only statement.
    assert_eq!(PAGE_CONNECTION_ACQUISITIONS.with(std::cell::Cell::get), 3);
}

/// The strides of one page share one byte budget. With a budget each, a page
/// holds as many as it took strides.
#[test]
fn the_strides_of_a_page_share_its_byte_budget() {
    // Sixteen rows to a page, and strides of 2, 4, 8 and then 16: the last one
    // starts with room for two rows and would take sixteen on its own budget.
    let budget = SqliteEventStore::MAX_PAGE_BYTES_PER_STATEMENT;
    let data = i64::try_from(budget / 16).expect("a small payload");
    let single = Window {
        lo: 1,
        hi: 1,
        budget: 1,
        backwards: false,
    };
    let store = seeded(40, data);
    let query = Query::from_items([item(&["Odd"], &["b:half"]), item(&[], &["a:all"])])
        .expect("a non-empty item list");
    let mut cursor = cursor_under(&store, &query, ReadOptions::new());
    let mut read = 0;
    while !cursor.finished {
        // As if the page before had covered one position.
        cursor
            .strides
            .as_mut()
            .expect("the query is strided")
            .learn(single, 1);
        let page = cursor.fetch_page().expect("the page is read");
        assert!(resident(&page) <= budget, "{} bytes", resident(&page));
        read += page.rows.len();
        cursor.advance(&page);
    }
    assert_eq!(read, 40);
}

/// A page cut by its bytes ends where the first statement to be cut did, so a
/// query of two statements loses nothing under strides either.
///
/// The wrong implementation keeps what the statement that was not cut answered
/// further on, and resumes past the rows the other had still to give.
#[test]
fn a_byte_cut_across_two_statements_loses_nothing() {
    const EVENTS: i64 = 800;
    // Fifty rows to a cut, which only `a:all`, in the second statement, reaches.
    let data = SqliteEventStore::MAX_PAGE_BYTES_PER_STATEMENT / 50;
    let store = seeded(EVENTS, i64::try_from(data).expect("a small payload"));
    let query = Query::from_items(wide()).expect("a non-empty item list");
    assert_eq!(SqliteEventStore::planned_statement_count(&query), 2);
    let all = ReadOptions::new();
    for options in [all, all.backwards(), all.limit(700)] {
        assert_eq!(
            read(&store, &query, options),
            expected(EVENTS, &query, options),
            "under {options:?}"
        );
    }
}
