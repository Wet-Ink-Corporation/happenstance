//! What an append's guard costs on a long log (#604): how much of the log it
//! reads. An append is one request whatever its condition, which the tests
//! beside the transport hold.
//!
//! Beside the ingest port's tests for the live endpoint and the fresh schema
//! they already have. Nothing here ingests.

use happenstance_core::{
    AppendCondition, AppendError, Event, EventStore, Query, QueryItem, SequencePosition, Tags,
};

use super::endpoint::{LiveTransport, LiveTransportError, live_store};
use super::{append, event, select, send};
use crate::event_store::writer::NEWEST;
use crate::event_store::{NeonEventStore, decode_body};
use crate::transport::SqlStatement;

/// Events in the long log. Long enough that Postgres chooses the walk these
/// tests reject: at 5,000 it did not.
const LONG: usize = 20_000;

/// That no event carries `k:<tag>`, after `after` if it is given.
fn no(tag: &str, after: Option<SequencePosition>) -> AppendCondition {
    let tags = Tags::from_pairs([("k", tag)]).expect("test tags are valid");
    let item = QueryItem::tagged(tags).expect("the item names a tag");
    let condition = AppendCondition::new(Query::from_item(item));
    match after {
        Some(after) => condition.after_every_guard(after),
        None => condition,
    }
}

/// A log of `length` events after one that alone carries `k:first`, and that
/// first event's position.
async fn log_of(length: usize) -> (NeonEventStore<LiveTransport>, SequencePosition) {
    let store = live_store().await;
    let first = append(&store, &[event("Common", "first")]).await;
    let page: Vec<Event> = vec![event("Common", "common"); 125];
    for _ in 0..length / page.len() {
        append(&store, &page).await;
    }
    let analyze = format!("ANALYZE {}", store.config().qualified_event());
    let answer = send(&store, vec![SqlStatement::new(analyze)]).await;
    assert!(answer.is_success(), "the table's statistics are collected");
    (store, first)
}

/// Rows Postgres read and threw away to answer `condition`'s guard.
async fn discarded(store: &NeonEventStore<LiveTransport>, condition: &AppendCondition) -> usize {
    let guard = store.guard(condition);
    // The append function gives the parameter its type. Sent on its own it has
    // none, so it is cast here.
    let sql = guard
        .sql
        .expect("a condition renders a guard")
        .replace("$1", "($1::text[])");
    let explain = SqlStatement::with_params(
        format!("EXPLAIN (ANALYZE, COSTS OFF, TIMING OFF) {sql}"),
        vec![guard.values.into()],
    );
    let answer = send(store, vec![explain]).await;
    let body = decode_body::<LiveTransportError>(&answer, usize::MAX)
        .expect("the guard is planned and run");
    let plan = body.result_sets().first().expect("a plan is a result set");
    (0..)
        .map_while(|row| plan.text(row, "QUERY PLAN"))
        .filter(|line| line.contains("Rows Removed by"))
        .filter_map(|line| line.rsplit(' ').next())
        .map(|rows| rows.parse::<usize>().expect("a plan counts rows"))
        .sum()
}

/// A guard throws away a page of the log at most, whatever its tag. It may
/// still read every event that matches.
///
/// Rejects one `max(position)` over the table, which Postgres answers by
/// walking back over the whole log when nothing in it matches: the case of
/// every append its condition lets through.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_guard_does_not_read_the_whole_log() {
    let (store, first) = log_of(LONG).await;
    let plan = select(&store, "EXPLAIN SELECT 1".to_owned()).await;
    assert!(
        plan.text(0, "QUERY PLAN").is_some(),
        "a plan's column has another name, so nothing below would count"
    );

    let page = usize::try_from(NEWEST).expect("a page is small");
    for (case, condition) in [
        ("a tag no event carries", no("absent", None)),
        ("a tag only the first event carries", no("first", None)),
        ("the same, already read", no("first", Some(first))),
        ("a tag every other event carries", no("common", None)),
    ] {
        let read = discarded(&store, &condition).await;
        // Twice, because an index may answer with a few rows the guard's own
        // boundary then drops.
        assert!(
            read <= 2 * page,
            "a guard on {case} threw away {read} rows of a log of {LONG}, and a page is {page}"
        );
    }
}

/// A conflict older than the page the guard starts with is still a conflict,
/// and is not one after its position has been read.
///
/// Rejects a guard that looks through the newest events and stops there.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_guard_finds_a_conflict_older_than_its_first_page() {
    let page = usize::try_from(NEWEST).expect("a page is small");
    let (store, first) = log_of(2 * page).await;

    let refused = store
        .append(&[event("Late", "late")], Some(&no("first", None)))
        .await
        .expect_err("the log's first event violates the condition");
    let AppendError::ConditionViolated(violated) = refused else {
        panic!("refused for another reason: {refused:?}");
    };
    assert_eq!(violated.conflicting_position, Some(first));

    store
        .append(&[event("Late", "late")], Some(&no("first", Some(first))))
        .await
        .expect("nothing after the first event carries its tag");
}
