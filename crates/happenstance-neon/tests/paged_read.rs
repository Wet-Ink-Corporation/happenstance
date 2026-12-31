//! A read longer than one page, offline (#601).
//!
//! The live tests beside the store's `ingest` module show that the pages of a
//! real log agree. These show what the second request asks for, over a transport
//! that answers from a script, so they run where no endpoint is configured.

use core::cell::RefCell;
use core::future::{Future, ready};
use core::pin::pin;
use core::task::{Context, Poll, Waker};
use std::collections::VecDeque;

use futures_core::Stream as _;
use happenstance_core::{EventStore, Query, ReadOptions};
use happenstance_neon::{HttpResponse, NeonConfig, NeonEventStore, SqlRequest, SqlTransport};

/// A page of events at `positions`, naming `ceiling` if it may not be the last.
fn page(positions: &[u64], ceiling: Option<u64>) -> String {
    let ceiling = ceiling.map_or("null".to_owned(), |ceiling| format!(r#""{ceiling}""#));
    let rows: Vec<String> = positions
        .iter()
        .map(|position| {
            format!(
                r#"{{"position":"{position}","event_type":"Enrolled","data":"3q2+7w==","metadata":null,"tags":[],"origin_store":"HYfjIWOxSmyhl/na/L7bag==","origin_position":"{position}","recorded_at":"1757203200000","ceiling":{ceiling}}}"#
            )
        })
        .collect();
    format!(
        r#"{{"fields":[],"command":"SELECT","rowCount":{},"rows":[{}]}}"#,
        rows.len(),
        rows.join(",")
    )
}

/// Answers each request with the next line of a script, and fails after it.
#[derive(Debug)]
struct Script {
    answers: RefCell<VecDeque<String>>,
    asked: RefCell<Vec<String>>,
}

impl Script {
    fn of(answers: impl IntoIterator<Item = String>) -> Self {
        Self {
            answers: RefCell::new(answers.into_iter().collect()),
            asked: RefCell::default(),
        }
    }
}

impl SqlTransport for &Script {
    type Error = std::io::Error;

    fn round_trip(
        &self,
        request: SqlRequest,
    ) -> impl Future<Output = Result<HttpResponse, Self::Error>> {
        self.asked.borrow_mut().extend(
            request
                .statements
                .into_iter()
                .map(|statement| statement.query),
        );
        ready(
            self.answers
                .borrow_mut()
                .pop_front()
                .map(|answer| HttpResponse::new(200, answer))
                .ok_or_else(|| std::io::Error::other("the script has ended")),
        )
    }

    fn reads_settled(&self) -> impl Future<Output = ()> {
        ready(())
    }
}

/// Reads to the end: each event's position, and `None` for an error.
fn drain(script: &Script, options: ReadOptions) -> Vec<Option<u64>> {
    let store = NeonEventStore::new(script, NeonConfig::default());
    let query = Query::all();
    let mut stream = pin!(store.read(&query, options));
    let mut cx = Context::from_waker(Waker::noop());
    let mut read = Vec::new();
    // Every answer is ready, so a pending poll would be a lost wake.
    while let Poll::Ready(Some(item)) = stream.as_mut().poll_next(&mut cx) {
        read.push(item.ok().map(|event| event.position.get()));
    }
    assert!(
        stream.as_mut().poll_next(&mut cx).is_ready(),
        "the stream has ended and is not waiting"
    );
    read
}

/// Rejects a second page that starts over, looks at the frontier again, or
/// counts the limit anew.
#[test]
fn a_second_page_continues_the_first_beneath_its_ceiling() {
    let script = Script::of([page(&[2, 5], Some(9)), page(&[7], Some(9))]);
    let read = drain(&script, ReadOptions::new().limit(3));

    assert_eq!(read, [Some(2), Some(5), Some(7)]);
    let asked = script.asked.borrow();
    let [first, second] = asked.as_slice() else {
        panic!("a limit met by two pages asks for two: {asked:?}");
    };
    assert!(first.contains("pg_current_snapshot()"), "{first}");
    assert!(first.ends_with("LIMIT 3"), "{first}");
    assert!(!second.contains("pg_current_snapshot()"), "{second}");
    assert!(second.contains("position <= 9"), "{second}");
    assert!(second.contains("position > 5"), "{second}");
    assert!(second.ends_with("LIMIT 1"), "{second}");
}

/// Rejects a backwards read whose second page goes back up the log.
#[test]
fn a_backwards_second_page_goes_on_down() {
    let script = Script::of([page(&[9, 5], Some(9)), page(&[2], None)]);
    let read = drain(&script, ReadOptions::new().backwards());

    assert_eq!(read, [Some(9), Some(5), Some(2)]);
    let asked = script.asked.borrow();
    let [_, second] = asked.as_slice() else {
        panic!("a page that names no ceiling is the last: {asked:?}");
    };
    assert!(second.contains("position < 5"), "{second}");
}

/// Rejects a read that ends quietly when a later page fails, which would look
/// like a shorter log.
#[test]
fn a_failed_second_page_is_an_error_after_the_first_pages_events() {
    let script = Script::of([page(&[2, 5], Some(9))]);

    assert_eq!(
        drain(&script, ReadOptions::new()),
        [Some(2), Some(5), None],
        "the events that arrived, then the error, then the end"
    );
}
