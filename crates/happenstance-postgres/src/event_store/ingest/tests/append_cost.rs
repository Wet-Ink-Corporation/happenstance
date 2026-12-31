//! What an append costs on a long log (#604): how much of the log its guard
//! reads, and how many times it goes to the server.
//!
//! Beside the ingest port's tests for the live server and the fresh schema they
//! already have. Nothing here ingests.

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

use happenstance_core::{
    AppendCondition, AppendError, Event, EventStore, Query, QueryItem, SequencePosition, Tags,
};
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};

use super::{append, event, live_store, server};
use crate::event_store::PostgresEventStore;
use crate::event_store::writer::{Guard, NEWEST};

/// Events in the long log: many times what a guard may read.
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

/// A log of [`LONG`] events after one that alone carries `k:first`, and that
/// first event's position.
async fn long_log() -> (PostgresEventStore, SequencePosition) {
    let store = live_store().await;
    let first = append(&store, &[event("Common", "first")]).await;
    let page: Vec<Event> = vec![event("Common", "common"); 100];
    for _ in 0..LONG / page.len() {
        append(&store, &page).await;
    }
    sqlx::query("ANALYZE event")
        .execute(store.pool())
        .await
        .expect("the table's statistics are collected");
    (store, first)
}

/// Rows Postgres read and threw away to answer `condition`'s guard.
async fn discarded(store: &PostgresEventStore, condition: &AppendCondition) -> usize {
    let guard = Guard::of(condition);
    let sql = guard.sql.expect("a condition renders a guard");
    let explain = format!("EXPLAIN (ANALYZE, COSTS OFF, TIMING OFF) {sql}");
    let plan: Vec<String> = sqlx::query_scalar(&explain)
        .bind(&guard.values)
        .fetch_all(store.pool())
        .await
        .expect("the guard is planned and run");
    plan.iter()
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
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_guard_does_not_read_the_whole_log() {
    let (store, first) = long_log().await;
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
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_guard_finds_a_conflict_older_than_its_first_page() {
    let (store, first) = long_log().await;

    let refused = EventStore::append(&store, &[event("Late", "late")], Some(&no("first", None)))
        .await
        .expect_err("the log's first event violates the condition");
    let AppendError::ConditionViolated(violated) = refused else {
        panic!("refused for another reason: {refused:?}");
    };
    assert_eq!(violated.conflicting_position, Some(first));

    EventStore::append(
        &store,
        &[event("Late", "late")],
        Some(&no("first", Some(first))),
    )
    .await
    .expect("nothing after the first event carries its tag");
}

/// A relay to the server that counts how often its one client asks and waits.
///
/// The standard library's blocking sockets on threads of their own, because the
/// test's runtime is busy being the client. Each thread ends when its side of
/// the connection does.
struct Relay {
    address: SocketAddr,
    round_trips: Arc<AtomicUsize>,
    /// Ends when the client's connection does.
    thread: thread::JoinHandle<io::Result<()>>,
}

impl Relay {
    /// Listens for one client and connects it to `server`.
    fn to(server: (String, u16)) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("a local port is free");
        let address = listener
            .local_addr()
            .expect("a bound socket has an address");
        let round_trips = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&round_trips);
        let relay = thread::Builder::new().name("relay".to_owned());
        let relaying = relay.spawn(move || -> io::Result<()> {
            let (client, _) = listener.accept()?;
            let upstream = TcpStream::connect(server)?;
            // An answer has to be recorded before the client can see it and ask
            // again, or two asks count as one. `carry` records it first, and
            // `SeqCst` keeps that order for the other threads that look.
            // Starts true, so the first thing the client says is counted.
            let answered = AtomicBool::new(true);
            thread::scope(|scope| {
                let asking = scope.spawn(|| {
                    carry(&client, &upstream, || {
                        if answered.swap(false, Ordering::SeqCst) {
                            counter.fetch_add(1, Ordering::SeqCst);
                        }
                    })
                });
                let answering = carry(&upstream, &client, || {
                    answered.store(true, Ordering::SeqCst);
                });
                asking
                    .join()
                    .map_err(|_| io::Error::other("the asking side panicked"))?
                    .and(answering)
            })
        });
        Self {
            address,
            round_trips,
            thread: relaying.expect("the relay's thread starts"),
        }
    }
}

/// Copies `from` into `into`, calling `seen` before each piece is passed on.
fn carry(mut from: &TcpStream, mut into: &TcpStream, seen: impl Fn()) -> io::Result<()> {
    let mut buffer = [0; 8192];
    loop {
        let read = from.read(&mut buffer)?;
        let Some(piece) = buffer.get(..read).filter(|piece| !piece.is_empty()) else {
            return into.shutdown(Shutdown::Write);
        };
        seen();
        into.write_all(piece)?;
    }
}

/// Round trips `relay` has carried once `pool`'s one connection is idle.
async fn settled(pool: &PgPool, relay: &Relay) -> usize {
    // The pool checks a connection when it is handed back, on a task of its
    // own. Its only connection cannot be taken again before that has finished.
    let connection = pool.acquire().await.expect("the connection is idle");
    let carried = relay.round_trips.load(Ordering::SeqCst);
    drop(connection);
    carried
}

/// An append with a condition costs the round trips of `SELECT 1`, which is
/// one and whatever the pool spends on its own checks.
///
/// Rejects an append that opens a transaction, reads its guard or the store's
/// identity on its own, or commits: each is another wait for the network.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn an_append_is_one_round_trip() {
    const TIMES: usize = 10;
    const ONE: &str = "SELECT 1";
    let schema = server::fresh_schema_name();
    crate::migration::apply(&server::pool_onto(&schema).await)
        .await
        .expect("a fresh schema migrates");

    let options: PgConnectOptions = server::server_url()
        .await
        .parse()
        .expect("the server's URL parses");
    let relay = Relay::to((options.get_host().to_owned(), options.get_port()));
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            options
                .host("127.0.0.1")
                .port(relay.address.port())
                .options([("search_path", schema.as_str())]),
        )
        .await
        .expect("the relay reaches the server");
    let store = PostgresEventStore::new(pool.clone());
    let condition = no("absent", None);

    // Prepares both statements, which costs a round trip once per connection.
    sqlx::query(ONE).execute(&pool).await.expect("answers");
    EventStore::append(&store, &[event("Warm", "a")], Some(&condition))
        .await
        .expect("nothing carries the tag");

    let before = settled(&pool, &relay).await;
    for _ in 0..TIMES {
        sqlx::query(ONE).execute(&pool).await.expect("answers");
    }
    let between = settled(&pool, &relay).await;
    for _ in 0..TIMES {
        EventStore::append(&store, &[event("Counted", "a")], Some(&condition))
            .await
            .expect("nothing carries the tag");
    }
    let after = settled(&pool, &relay).await;
    pool.close().await;
    let relayed = relay.thread.join().expect("the relay does not panic");
    relayed.expect("the relay carries everything to its end");

    let (selects, appends) = (between - before, after - between);
    assert!(selects >= TIMES, "the relay counted {selects} for {TIMES}");
    assert_eq!(
        appends, selects,
        "{TIMES} appends cost {appends} round trips, and as many `{ONE}` cost {selects}"
    );
}
