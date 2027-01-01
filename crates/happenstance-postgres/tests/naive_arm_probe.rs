//! Does the naive arm actually break, and does CF-13's schedule reach it?
//!
//! `tests/rule_controls.rs` found that
//! `nothing_below_an_observed_position_appears_later` **passes** against the
//! naive arm. Two things could explain that and they have opposite consequences:
//!
//! 1. **The naive arm is not actually broken** — removing the frontier predicate
//!    changes nothing observable, and the mechanism this adapter ships is
//!    unnecessary.
//! 2. **The rule's schedule cannot reach the defect** — the arm is broken and the
//!    rule cannot create the window in which it shows.
//!
//! The first would be a finding about the adapter and the second a finding about
//! the rule, and guessing between them is exactly the mistake this file exists to
//! avoid. So this constructs the inversion **by hand**, with the commit ordering
//! under the test's control rather than the runtime's, and asks the arm directly.
//!
//! # Why the ordering cannot be left to `poll_once`
//!
//! CF-13 interleaves two appends by polling each future once per step: the slow
//! writer starts, the fast writer starts, the fast writer commits, then the slow
//! one. That works for an adapter whose `append` advances only while it is being
//! polled.
//!
//! This adapter's does not. `append` hands its work to the runtime
//! (`PostgresEventStore::on_runtime`), because `sqlx` needs a runtime in
//! thread-local scope and the suite's concurrency contenders have none. So one
//! poll returns `Pending` having *committed to* the whole append, and the runtime
//! finishes it whenever it finishes — the schedule is the runtime's, not the
//! rule's.
//!
//! Below, both writers are the store's own `append`, and a trigger stops one of
//! them between its draw and its rows, so "take a position", "commit", and
//! "read" happen in exactly the order written. Raw `sqlx` transactions drove it
//! until #586, and proved only what those transactions did.

#![cfg(all(happenstance_naive_arm, not(target_arch = "wasm32")))]
#![allow(clippy::unwrap_used)]

mod support;

use std::time::Duration;

use happenstance_core::{Event, EventStore, Query, ReadOptions, SendEventStore, SequencePosition};
use happenstance_postgres::event_store::PostgresEventStore;
use happenstance_postgres::sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use happenstance_postgres::sqlx::{self, Executor as _, PgPool};
use support::PostgresFixture;

/// Every position a read yields right now, through the store's own read path.
async fn visible(store: &PostgresEventStore) -> Vec<u64> {
    let query = Query::all();
    let stream = SendEventStore::read(store, &query, ReadOptions::new());
    happenstance_core::collect(stream)
        .await
        .expect("a read against a live store should succeed")
        .into_iter()
        .map(|event| event.position.get())
        .collect()
}

/// The advisory lock the slow writer waits on between its draw and its rows.
const GATE: i64 = 570;

/// What the slow writer's sessions call themselves, which is how the trigger
/// knows them.
const SLOW_WRITER: &str = "naive_arm_probe slow writer";

/// Stops the slow writer at its first `INSERT`, before it writes a row and so
/// after it has drawn its positions, in whatever statement it drew them.
///
/// A statement trigger, so it fires before the rows are even built. Nobody else
/// is stopped, so the fast writer's append is the one that ships.
const PAUSE_THE_SLOW_WRITER: &str = "\
    CREATE FUNCTION pause_the_slow_writer() RETURNS trigger LANGUAGE plpgsql AS $pause$ \
    BEGIN \
        IF current_setting('application_name') = 'naive_arm_probe slow writer' THEN \
            PERFORM pg_advisory_xact_lock(570); \
        END IF; \
        RETURN NULL; \
    END $pause$; \
    CREATE TRIGGER pause_the_slow_writer BEFORE INSERT ON event \
    FOR EACH STATEMENT EXECUTE FUNCTION pause_the_slow_writer()";

/// How long anything here may wait for the server before the arrangement is
/// called broken.
const DEADLINE: Duration = Duration::from_secs(20);

/// The inversion, against whichever arm is passed, through the store's own
/// `append` on both sides.
///
/// Returns the positions observed after the *fast* writer commits, and again
/// after the *slow* one does. A store that satisfies ES-10 never shows a
/// position in the second list that is lower than one already in the first.
///
/// # Why the sequence is warmed (#570)
///
/// Postgres gives a transaction an id when it first writes, and `nextval`
/// counts as a write only when it logs the sequence: on a sequence's first
/// call, and then on every thirty-second. This probe used to take the slow
/// writer's position with that first call, so its transaction had an id by
/// accident, and the shipped arm passed for a reason no deployment has. The
/// warm-up spends that call.
async fn observe_inversion(
    fixture: &PostgresFixture,
    store_is_naive: bool,
) -> (Vec<u64>, Vec<u64>) {
    let store = if store_is_naive {
        PostgresEventStore::new_naive(fixture.pool_for_test().await)
    } else {
        PostgresEventStore::new(fixture.pool_for_test().await)
    };
    let pool = store.pool().clone();
    pool.execute("SELECT nextval('event_position_seq')")
        .await
        .expect("the sequence should warm");
    pool.execute(PAUSE_THE_SLOW_WRITER)
        .await
        .expect("the pause should install");

    let mut gate = pool.acquire().await.expect("the gate should connect");
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(GATE)
        .execute(&mut *gate)
        .await
        .expect("the gate should close");

    // The slow writer draws the lower position and stops there: allocated, and
    // not yet published.
    let slow = tokio::spawn(append_slowly(slow_pool(fixture, &pool).await));
    wait_for_the_slow_writer(&pool).await;

    // The fast writer draws the higher position, and commits first.
    let fast_position = SendEventStore::append(&store, &[written_by("FastWriter")], None)
        .await
        .expect("the fast writer should commit");
    let after_fast = visible(&store).await;

    // Only now does the lower position land.
    sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(GATE)
        .execute(&mut *gate)
        .await
        .expect("the gate should open");
    let slow_position = tokio::time::timeout(DEADLINE, slow)
        .await
        .expect("the slow writer should finish once the gate is open")
        .expect("the slow writer's task should not panic");
    assert!(
        fast_position > slow_position,
        "the slow writer must draw first, or this probe proves nothing: \
         slow {slow_position:?}, fast {fast_position:?}"
    );

    tokio::time::timeout(DEADLINE, async {
        while !support::frontier_passes_every_row(&pool).await {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the frontier should pass two committed rows");
    let after_slow = visible(&store).await;
    (after_fast, after_slow)
}

/// A pool of its own for the slow writer, onto the fixture's schema and under
/// the name the trigger stops.
async fn slow_pool(fixture: &PostgresFixture, pool: &PgPool) -> PgPool {
    let options = PgConnectOptions::clone(&pool.connect_options())
        .application_name(SLOW_WRITER)
        .options([("search_path", fixture.schema())]);
    PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("the slow writer should connect")
}

/// One unconditional append through the shipped store. The frontier plays no
/// part in an append, so both arms' writers are this one.
async fn append_slowly(pool: PgPool) -> SequencePosition {
    SendEventStore::append(
        &PostgresEventStore::new(pool),
        &[written_by("SlowWriter")],
        None,
    )
    .await
    .expect("the slow writer should commit")
}

/// One event of `kind`.
fn written_by(kind: &str) -> Event {
    Event::new(kind, vec![0]).expect("a valid event type")
}

/// Waits until the slow writer is stopped at the gate, and so has drawn.
async fn wait_for_the_slow_writer(pool: &PgPool) {
    let stopped = async {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_locks l JOIN pg_stat_activity a USING (pid) \
                 WHERE a.application_name = $1 AND l.locktype = 'advisory' AND NOT l.granted)",
            )
            .bind(SLOW_WRITER)
            .fetch_one(pool)
            .await
            .expect("pg_locks should read");
            if waiting {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(DEADLINE, stopped)
        .await
        .expect("a broken arrangement: the slow writer never reached the gate");
}

/// The naive arm must show the inversion. If it does not, the mechanism this
/// adapter ships is unnecessary and that is the finding.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn the_naive_arm_admits_a_position_beneath_one_already_observed() {
    let fixture = PostgresFixture::new();
    let (after_fast, after_slow) = observe_inversion(&fixture, true).await;

    println!("naive   | after fast commit: {after_fast:?}");
    println!("naive   | after slow commit: {after_slow:?}");

    let highest_seen = after_fast.iter().copied().max();
    let appeared_below = highest_seen.is_some_and(|high| {
        after_slow
            .iter()
            .any(|&position| position < high && !after_fast.contains(&position))
    });

    assert!(
        appeared_below,
        "the naive arm did NOT invert: {after_fast:?} then {after_slow:?}. \
         If this holds, removing the frontier predicate changes nothing a reader \
         can see, and the mechanism this adapter ships is not buying what it claims."
    );
}

/// The shipped arm must not.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn the_shipped_arm_never_admits_a_position_beneath_one_already_observed() {
    let fixture = PostgresFixture::new();
    let (after_fast, after_slow) = observe_inversion(&fixture, false).await;

    println!("shipped | after fast commit: {after_fast:?}");
    println!("shipped | after slow commit: {after_slow:?}");

    let highest_seen = after_fast.iter().copied().max();
    let appeared_below = highest_seen.is_some_and(|high| {
        after_slow
            .iter()
            .any(|&position| position < high && !after_fast.contains(&position))
    });

    assert!(
        !appeared_below,
        "the SHIPPED arm inverted: {after_fast:?} then {after_slow:?}. \
         The frontier predicate is not doing what this adapter claims for it."
    );
}

/// Proof that `EventStore` is still what generic code binds. Unrelated to the
/// probe; here because this target is the only one that names both flavours.
#[allow(dead_code)]
fn generic_code_binds_the_bare_flavour<S: EventStore>() {}
