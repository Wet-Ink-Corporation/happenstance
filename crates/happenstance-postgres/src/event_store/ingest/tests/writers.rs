//! Writers beside each other, with the order they move in set by the test
//! (#586): what migration 5's functions promise a reader (ES-10) and an append
//! condition, on both write paths.
//!
//! Every interleaving here is forced and none is raced. A writer stops where a
//! trigger waits on an advisory lock the test holds, between its draw and its
//! rows, which is the window both defects lived in. Beside the ingest port's
//! tests because an append and an ingest are held to the same order.

use std::str::FromStr;

use happenstance_core::{
    AppendCondition, AppendError, Event, Query, QueryItem, SendEventStore, SequencePosition, Tags,
};
use happenstance_sync::{IngestError, IngestGroup, SendIngestStore};
use sqlx::pool::PoolConnection;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{Connection as _, Executor as _, PgPool, Postgres};
use tokio::time::{Duration, sleep, timeout};

use super::settle::{settle, settles};
use super::{append, event, id, ingest, peer, rows, server, shipped, shown};
use crate::error::PostgresEventStoreError;
use crate::event_store::PostgresEventStore;
use crate::migration;

/// How long a step may take before the arrangement is called broken.
const DEADLINE: Duration = Duration::from_secs(20);

/// The advisory key space of the gates, and one gate in it per writer.
const GATES: i32 = 586;
const FIRST: i32 = 1;
const SECOND: i32 = 2;

/// Stops any `INSERT` of an event typed `Gate<n>` at gate `n`.
const INSTALL_GATES: &str = "\
    CREATE FUNCTION wait_at_gate() RETURNS trigger LANGUAGE plpgsql AS $gate$ \
    BEGIN \
        PERFORM pg_advisory_xact_lock_shared(586, substr(NEW.event_type, 5)::integer); \
        RETURN NEW; \
    END $gate$; \
    CREATE TRIGGER wait_at_gate BEFORE INSERT ON event FOR EACH ROW \
    WHEN (NEW.event_type LIKE 'Gate%') EXECUTE FUNCTION wait_at_gate()";

/// Both gates, shut until each is opened, on a connection of their own.
struct Gates(PoolConnection<Postgres>);

impl Gates {
    async fn shut(pool: &PgPool) -> Self {
        pool.execute(INSTALL_GATES)
            .await
            .expect("the gates install");
        let mut connection = pool.acquire().await.expect("the gates connect");
        for gate in [FIRST, SECOND] {
            sqlx::query("SELECT pg_advisory_lock($1, $2)")
                .bind(GATES)
                .bind(gate)
                .execute(&mut *connection)
                .await
                .expect("a gate shuts");
        }
        Self(connection)
    }

    async fn open(&mut self, gate: i32) {
        sqlx::query("SELECT pg_advisory_unlock($1, $2)")
            .bind(GATES)
            .bind(gate)
            .execute(&mut *self.0)
            .await
            .expect("a gate opens");
    }
}

/// Polls `query`, which answers whether something is waiting, until it is.
async fn until_waiting(pool: &PgPool, query: &str, on: i32) {
    let waiting = async {
        loop {
            let waiting: bool = sqlx::query_scalar(query)
                .bind(on)
                .fetch_one(pool)
                .await
                .expect("pg_locks reads");
            if waiting {
                return;
            }
            sleep(Duration::from_millis(5)).await;
        }
    };
    timeout(DEADLINE, waiting)
        .await
        .unwrap_or_else(|_| panic!("a broken arrangement: nothing ever waited: {query} on {on}"));
}

/// Waits until a writer stands at `gate`, and so has drawn its positions.
async fn stopped_at(pool: &PgPool, gate: i32) {
    let query = "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE locktype = 'advisory' \
                 AND classid = 586 AND objid = $1::oid AND objsubid = 2 AND NOT granted)";
    until_waiting(pool, query, gate).await;
}

/// Waits until `count` writers wait for a type or tag, rather than for a gate.
async fn waiting_for_a_key(pool: &PgPool, count: i32) {
    let query = "SELECT count(*) = $1 FROM pg_locks WHERE locktype = 'advisory' \
                 AND objsubid = 1 AND NOT granted";
    until_waiting(pool, query, count).await;
}

/// The positions a read shows at this moment, without waiting for the rest: a
/// test here holds the frontier back on purpose, and asks what that hides.
async fn seen(store: &PostgresEventStore) -> Vec<SequencePosition> {
    shown(store)
        .await
        .into_iter()
        .map(|held| held.position)
        .collect()
}

/// A migrated store and its schema's name.
async fn named_store() -> (PostgresEventStore, String) {
    let schema = server::fresh_schema_name();
    let pool = server::pool_onto(&schema).await;
    migration::apply(&pool)
        .await
        .expect("the migrations apply to a fresh schema");
    (PostgresEventStore::new(pool), schema)
}

/// A second store on `schema`, whose sessions run with `setting`.
async fn store_with(schema: &str, setting: (&str, &str)) -> PostgresEventStore {
    let options = PgConnectOptions::from_str(server::server_url().await)
        .expect("the server's URL parses")
        .options([("search_path", schema), setting]);
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(options)
        .await
        .expect("a second pool onto the schema opens");
    PostgresEventStore::new(pool)
}

/// The condition that no event tagged `k:<tag>` is held.
fn none_tagged(tag: &str) -> AppendCondition {
    let tags = Tags::from_pairs([("k", tag)]).expect("a valid tag");
    AppendCondition::new(Query::from_item(
        QueryItem::tagged(tags).expect("a tag constrains an item"),
    ))
}

/// Rows whose `xmin` is no newer than the transaction id that preceded their
/// draw. `age` counts back from now, so the newer id has the lower age.
async fn rows_under_their_first_id(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM event WHERE age(xmin) >= \
         age(((xact_id::text::numeric % 4294967296)::text)::xid)",
    )
    .fetch_one(pool)
    .await
    .expect("a count of a reachable schema answers")
}

/// The frontier's question has the right answer wherever the 32-bit counter
/// stands, and for a row written before it last wrapped.
///
/// Rejects comparing two ids by `age`, or by any order that wraps: a row two
/// billion transactions old then counts as unfinished, and a log not written to
/// since reads as empty.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_row_is_settled_whatever_the_wrap() {
    let (store, _) = named_store().await;
    for (written, seen, settled) in [
        // Below the oldest running transaction, at it, and between it and the
        // newest, running or not.
        ("99", "100:110:100,105", true),
        ("100", "100:110:100,105", false),
        ("104", "100:110:100,105", false),
        ("109", "100:110:100,105", false),
        // Nothing is running, so everything visible is settled.
        ("99", "100:100:", true),
        // Older than half the counter, so written before it wrapped.
        ("2147483900", "100:110:100", true),
        ("4294967295", "100:110:100", true),
        ("730", "2900000000:2900000001:2900000000", true),
        // The running ones lie across the wrap.
        ("4294967289", "4294967290:4294967300:4294967290", true),
        ("4294967290", "4294967290:4294967300:4294967290", false),
        ("3", "4294967290:4294967300:4294967290", false),
        // Later turns of the counter.
        ("99", "12884901988:12884901998:12884901988", true),
        ("100", "12884901988:12884901998:12884901988", false),
    ] {
        let answer: bool = sqlx::query_scalar("SELECT event_settled($1::xid, $2::pg_snapshot)")
            .bind(written)
            .bind(seen)
            .fetch_one(store.pool())
            .await
            .expect("the function answers");
        assert_eq!(answer, settled, "{written} under {seen}");
    }
}

/// Every row is written under an id newer than the one its transaction took
/// before it drew, on both write paths and after an ingested group is stamped.
///
/// Rejects an insert outside the subtransaction, and a stamp outside it: either
/// puts the first id on the row, and the frontier may then pass it early.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn every_row_carries_an_id_newer_than_its_draw() {
    let store = super::live_store().await;
    append(&store, &[event("Local", "a"), event("Local", "b")]).await;
    let from = peer(0x71);
    let one = [
        shipped(id(from, 1), 1, event("Shipped", "a")),
        shipped(id(from, 2), 2, event("Shipped", "b")),
    ];
    let two = [shipped(id(from, 3), 3, event("Shipped", "c"))];
    let compensation = [event("Compensated", "c")];
    ingest(
        &store,
        &[
            IngestGroup::new(&one, &[]),
            IngestGroup::new(&two, &compensation),
        ],
    )
    .await
    .expect("two groups land");

    assert_eq!(rows(&store).await, 6);
    assert_eq!(rows_under_their_first_id(store.pool()).await, 0);
}

/// A row waits for every writer that drew beneath it (#570), and shows only
/// what may be shown: the transaction ids below are taken, and the positions
/// drawn, in the order that lost an event.
///
/// The upper writer takes its id, the lower one takes its own and draws, then
/// the upper one draws and commits. Its first id is now older than anything
/// running, and its row still must not be shown.
///
/// With `restamped`, the upper writer then updates its own row outside the
/// subtransaction, which is what migration 5 forbids: the row takes the first
/// id back, is shown, and a reader has moved past the event that lands beneath
/// it.
async fn upper_row_shown_early(restamped: bool) -> bool {
    let (store, _) = named_store().await;
    let pool = store.pool();
    let mut upper = pool.begin().await.expect("a transaction opens");
    upper
        .execute("SELECT pg_current_xact_id()")
        .await
        .expect("the upper writer takes its id");

    let mut gates = Gates::shut(pool).await;
    let lower = tokio::spawn({
        // The task owns the handle it appends through.
        let store = store.clone();
        async move { SendEventStore::append(&store, &[event("Gate1", "lower")], None).await }
    });
    stopped_at(pool, FIRST).await;

    let mut savepoint_after_draw = {
        let drawn: Vec<i64> = sqlx::query_scalar("SELECT event_draw(1)")
            .fetch_one(&mut *upper)
            .await
            .expect("the upper writer draws");
        let mut savepoint = upper.begin().await.expect("a savepoint opens");
        sqlx::query(
            "SELECT event_write($1, '{Upper}', '{\"\"}', '{NULL}', '{}', '{1}', '{0}', \
             '{\"\\\\x02020202020202020202020202020202\"}', '{1}', '{0}', $2, NULL)",
        )
        .bind(&drawn)
        .bind(drawn.first())
        .execute(&mut *savepoint)
        .await
        .expect("the upper writer writes");
        savepoint
    };
    if restamped {
        savepoint_after_draw
            .commit()
            .await
            .expect("the savepoint releases");
        upper
            .execute("UPDATE event SET recorded_at = 1 WHERE event_type = 'Upper'")
            .await
            .expect("the upper writer touches its row again");
    } else {
        savepoint_after_draw
            .execute("UPDATE event SET recorded_at = 1 WHERE event_type = 'Upper'")
            .await
            .expect("the upper writer touches its row again");
        savepoint_after_draw
            .commit()
            .await
            .expect("the savepoint releases");
    }
    upper.commit().await.expect("the upper writer commits");
    if restamped {
        // The row is under an id older than the lower writer's, so only some
        // other transaction on the server can still hide it. Wait for that to
        // end (#809).
        assert!(
            settles(pool).await,
            "the restamped row was never shown early: either migration 5's warning is wrong, or \
             another transaction stayed open on the server"
        );
    }
    let early = seen(&store).await;

    gates.open(FIRST).await;
    let lower = lower
        .await
        .expect("the lower writer's task finishes")
        .expect("the lower writer commits");
    settle(pool).await;
    let after = seen(&store).await;
    assert_eq!(after.len(), 2, "both are shown once both have committed");
    assert_eq!(after.first(), Some(&lower), "and the lower one is beneath");
    !early.is_empty()
}

/// See [`upper_row_shown_early`]. Rejects a frontier that asks only whether a
/// row's own transaction is older than every running one.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_row_is_not_shown_while_a_writer_holds_a_position_beneath_it() {
    assert!(!upper_row_shown_early(false).await);
}

/// The warning in migration 5, demonstrated: the same row, updated once more
/// outside its subtransaction, is shown early. If this ever fails, the warning
/// is wrong and the subtransaction may not be needed.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn an_update_outside_the_subtransaction_shows_a_row_early() {
    assert!(upper_row_shown_early(true).await);
}

/// An ingest of two groups, stopped in the first while another writer draws and
/// stops, commits without showing a reader anything above that writer's
/// position.
///
/// Rejects an ingest that draws for each group in turn: its second group would
/// draw above the other writer and be written under an id taken below it, so a
/// reader would see it and never come back for the event beneath.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn an_ingest_of_two_groups_hides_no_event_drawn_between_them() {
    let (store, _) = named_store().await;
    let pool = store.pool();
    let mut gates = Gates::shut(pool).await;
    let ingesting = tokio::spawn({
        // Each task owns the handle it writes through.
        let store = store.clone();
        async move {
            let from = peer(0x72);
            let one = [shipped(id(from, 1), 1, event("Gate1", "one"))];
            let two = [shipped(id(from, 2), 2, event("Shipped", "two"))];
            let compensation = [event("Compensated", "two")];
            SendIngestStore::ingest(
                &store,
                &[
                    IngestGroup::new(&one, &[]),
                    IngestGroup::new(&two, &compensation),
                ],
            )
            .await
        }
    });
    stopped_at(pool, FIRST).await;
    let appending = tokio::spawn({
        let store = store.clone();
        async move { SendEventStore::append(&store, &[event("Gate2", "between")], None).await }
    });
    stopped_at(pool, SECOND).await;

    gates.open(FIRST).await;
    ingesting
        .await
        .expect("the ingest's task finishes")
        .expect("both groups land");
    let highest = seen(&store).await.last().copied();

    gates.open(SECOND).await;
    let between = appending
        .await
        .expect("the append's task finishes")
        .expect("the append commits");
    assert!(
        highest.is_none_or(|highest| between > highest),
        "{between} landed beneath {highest:?}, which a reader had already seen"
    );
    settle(pool).await;
    assert_eq!(seen(&store).await.len(), 4, "every event is shown now");
}

/// A guard waits for a writer that could break it, and is then judged against
/// what that writer committed (#571). The writer asks for no condition, so the
/// guard is all that can notice: an unconditional append and an ingest, each
/// against a guard on its tag and one that names only types, the writer's last.
///
/// Rejects a guard decided by isolation level, which only another transaction
/// at that level takes part in: both would commit. And one that locks the first
/// of the types it names.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_guard_waits_for_a_writer_that_could_break_it() {
    for (by_ingest, by_type) in [(false, false), (true, false), (false, true), (true, true)] {
        let condition = if by_type {
            let types = QueryItem::of_types(["Absent", "Gate1"]).expect("two valid types");
            AppendCondition::new(Query::from_item(types))
        } else {
            none_tagged("seat")
        };
        let (store, _) = named_store().await;
        let pool = store.pool();
        let mut gates = Gates::shut(pool).await;
        let writing = tokio::spawn({
            // Each task owns the handle it writes through.
            let store = store.clone();
            async move {
                let taken = event("Gate1", "seat");
                if by_ingest {
                    let batch = [shipped(id(peer(0x73), 1), 1, taken)];
                    SendIngestStore::ingest(&store, &[IngestGroup::new(&batch, &[])])
                        .await
                        .map(drop)
                        .map_err(|error| error.to_string())
                } else {
                    SendEventStore::append(&store, &[taken], None)
                        .await
                        .map(drop)
                        .map_err(|error| error.to_string())
                }
            }
        });
        stopped_at(pool, FIRST).await;
        let guarded = tokio::spawn({
            let store = store.clone();
            async move {
                SendEventStore::append(&store, &[event("Reserved", "seat")], Some(&condition)).await
            }
        });
        waiting_for_a_key(pool, 1).await;

        gates.open(FIRST).await;
        writing
            .await
            .expect("the writer's task finishes")
            .expect("the unconditional write lands");
        let answer = guarded.await.expect("the guarded task finishes");

        let case = format!("by_ingest = {by_ingest}, by_type = {by_type}");
        assert!(
            matches!(answer, Err(AppendError::ConditionViolated(_))),
            "{case}: {answer:?}"
        );
        assert_eq!(rows(&store).await, 1, "{case}");
    }
}

/// The recipe migration 5 gives for rows of your own holds a guard up, and is
/// seen by it.
///
/// Rejects a recipe that starts at the draw: the guard would be judged while
/// the row was still to come, and both would commit.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn rows_written_by_the_documented_recipe_hold_a_guard_up() {
    let (store, _) = named_store().await;
    let mut own = store.pool().begin().await.expect("a transaction opens");
    own.execute("SELECT event_take_keys('{}', '{Taken}', '{k:seat}')")
        .await
        .expect("the recipe takes its locks");
    let drawn: Vec<i64> = sqlx::query_scalar("SELECT event_draw(1)")
        .fetch_one(&mut *own)
        .await
        .expect("the recipe draws");
    let mut savepoint = own.begin().await.expect("a savepoint opens");
    sqlx::query(
        "SELECT event_write($1, '{Taken}', '{\"\"}', '{NULL}', '{k:seat}', '{1}', '{1}', \
         '{\"\\\\x02020202020202020202020202020202\"}', '{1}', '{0}', $2, NULL)",
    )
    .bind(&drawn)
    .bind(drawn.first())
    .execute(&mut *savepoint)
    .await
    .expect("the recipe writes");
    savepoint.commit().await.expect("the savepoint releases");

    let guarded = tokio::spawn({
        // The task owns the handle it appends through.
        let store = store.clone();
        async move {
            SendEventStore::append(
                &store,
                &[event("Reserved", "seat")],
                Some(&none_tagged("seat")),
            )
            .await
        }
    });
    waiting_for_a_key(store.pool(), 1).await;
    own.commit().await.expect("the recipe commits");

    let answer = guarded.await.expect("the guarded task finishes");
    assert!(
        matches!(answer, Err(AppendError::ConditionViolated(_))),
        "{answer:?}"
    );
}

/// A writer takes its locks lowest key first: while the lowest is held by
/// someone else, it holds none of the others.
///
/// Rejects locks taken in the order a batch names them, under which two writers
/// that name the same tags in opposite orders wait for each other.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_writer_takes_its_locks_lowest_key_first() {
    let (store, _) = named_store().await;
    let pool = store.pool();
    let batch: Vec<Event> = (0..12).map(|n| event("Many", &n.to_string())).collect();
    let mut holding = pool.begin().await.expect("a transaction opens");
    holding
        .execute(
            "SELECT pg_advisory_xact_lock(min(hashtextextended(name, 'event'::regclass::oid::bigint))) \
             FROM (SELECT 'tag:k:' || n AS name FROM generate_series(0, 11) AS n \
             UNION ALL VALUES ('type:Many'), ('*')) AS names",
        )
        .await
        .expect("the lowest key is taken");

    let writing = tokio::spawn({
        // The task owns the handle it appends through.
        let store = store.clone();
        async move { SendEventStore::append(&store, &batch, None).await }
    });
    waiting_for_a_key(pool, 1).await;
    let held: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND granted AND pid IN \
         (SELECT pid FROM pg_locks WHERE locktype = 'advisory' AND NOT granted)",
    )
    .fetch_one(pool)
    .await
    .expect("pg_locks reads");
    assert_eq!(held, 0, "locks were taken above the one it waits for");

    holding.commit().await.expect("the holder ends");
    writing
        .await
        .expect("the writer's task finishes")
        .expect("the batch lands");
}

/// No draw has another's positions inside it, however many draw at once.
///
/// The frontier is a position, and a batch with another writer's position inside
/// it could be read in part (ES-18): that writer's row settles first, and shows
/// the rows beneath it only. A sync read would then page past the rest for good.
///
/// Raced and not forced, because nothing can be made to stop between two calls
/// of `nextval` in one statement. Each draw here is long enough that drawing
/// without the lock fails every time it has been tried.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_draw_is_one_run_of_positions() {
    let (store, _) = named_store().await;
    let mut drawing = Vec::new();
    for wanted in [500, 500, 500, 1] {
        // A pool is a handle, and each task owns one.
        let pool = store.pool().clone();
        drawing.push(tokio::spawn(async move {
            sqlx::query_scalar::<_, bool>(
                "SELECT bool_and(drawn[$1] - drawn[1] = $1 - 1 AND cardinality(drawn) = $1) \
                 FROM (SELECT event_draw($1) AS drawn FROM generate_series(1, 20)) AS draws",
            )
            .bind(wanted)
            .fetch_one(&pool)
            .await
            .expect("the draws answer")
        }));
    }
    for draws in drawing {
        assert!(draws.await.expect("a drawing task finishes"));
    }
}

/// A writer has a transaction id from the moment it draws, which is what lets a
/// reader see that it is there (#570).
///
/// Rejects leaving the id to `nextval`, which takes one only when it logs the
/// sequence: on its first call, and then on one in every 32. The draw before
/// the measured one spends that call.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_draw_leaves_its_writer_with_a_transaction_id() {
    let (store, _) = named_store().await;
    store
        .pool()
        .execute("SELECT event_draw(1)")
        .await
        .expect("the sequence is warmed");

    let mut drawing = store.pool().begin().await.expect("a transaction opens");
    drawing
        .execute("SELECT event_draw(1)")
        .await
        .expect("a position is drawn");
    let has_an_id: bool = sqlx::query_scalar("SELECT pg_current_xact_id_if_assigned() IS NOT NULL")
        .fetch_one(&mut *drawing)
        .await
        .expect("the transaction answers");
    assert!(has_an_id, "a writer drew, and no reader can tell");
}

/// The id comes before the draw and not after it.
///
/// Rejects the two the other way round: a reader between them would see neither
/// a writer nor a gap. Read off the text, because nothing can be made to stop
/// between two statements of one function.
#[test]
fn a_draw_takes_its_transaction_id_first() {
    let (_, draw) = migration::MIGRATION_5
        .split_once("FUNCTION event_draw(")
        .expect("migration 5 creates the draw");
    let id = draw
        .find("PERFORM pg_current_xact_id();")
        .expect("the draw takes an id");
    let position = draw
        .find("nextval('event_position_seq')")
        .expect("the draw calls nextval");
    assert!(
        id < position,
        "the position is drawn before the id is taken"
    );
}

/// A draw gives its lock back at once, and not at the end of the transaction.
///
/// Rejects holding it until then, which would put every batch that has to draw
/// alone behind every open transaction that has drawn. The locks are counted,
/// because the one a draw takes first is shared and another batch would not wait
/// for it.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_draw_holds_no_lock_once_it_returns() {
    let (store, _) = named_store().await;
    let mut drawing = store.pool().begin().await.expect("a transaction opens");
    drawing
        .execute("SELECT event_draw(3)")
        .await
        .expect("three positions are drawn");
    let held: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND pid = pg_backend_pid()",
    )
    .fetch_one(&mut *drawing)
    .await
    .expect("pg_locks reads");
    assert_eq!(held, 0, "the draw kept its lock");
}

/// A draw that is cut into even when it is made alone fails, and does not hand
/// back positions with another writer's among them.
///
/// Rejects trusting the second draw. The library cannot cut into it, so the
/// sequence is given a step here, which looks the same to a draw.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_draw_that_cannot_be_one_run_fails() {
    let (store, _) = named_store().await;
    store
        .pool()
        .execute("ALTER SEQUENCE event_position_seq INCREMENT BY 2")
        .await
        .expect("the sequence is altered");

    let refused = store
        .pool()
        .execute("SELECT event_draw(2)")
        .await
        .expect_err("the draw is refused");
    let code = refused
        .as_database_error()
        .and_then(sqlx::error::DatabaseError::code);
    assert_eq!(code.as_deref(), Some("55000"), "{refused}");
}

/// Writers that share no guard do not wait for each other, whatever types and
/// tags they have in common, and a guard on another tag waits for neither.
///
/// Rejects exclusive locks for writers, and one lock for every guard.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_stopped_writer_holds_up_only_a_guard_that_could_see_it() {
    let (store, _) = named_store().await;
    let mut gates = Gates::shut(store.pool()).await;
    let stopped = tokio::spawn({
        let store = store.clone();
        async move { SendEventStore::append(&store, &[event("Gate1", "seat")], None).await }
    });
    stopped_at(store.pool(), FIRST).await;

    timeout(DEADLINE, async {
        append(&store, &[event("Local", "seat")]).await;
        SendEventStore::append(
            &store,
            &[event("Local", "other")],
            Some(&none_tagged("other")),
        )
        .await
        .expect("a guard on another tag holds");
    })
    .await
    .expect("neither writer waits for the stopped one");

    gates.open(FIRST).await;
    stopped
        .await
        .expect("the stopped task finishes")
        .expect("the stopped append lands");
}

/// `lock_timeout` running out is busy on both paths, and writes nothing.
///
/// Rejects reporting it as a failure of the store, which a caller stops on, and
/// an ingest that leaves half its call behind.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_lock_timeout_is_busy() {
    let (store, schema) = named_store().await;
    let impatient = store_with(&schema, ("lock_timeout", "50ms")).await;
    let mut guarding = store.pool().begin().await.expect("a transaction opens");
    guarding
        .execute("SELECT event_take_keys('{tag:k:seat}', '{}', '{}')")
        .await
        .expect("a guard's lock is taken");

    let appended = SendEventStore::append(&impatient, &[event("Local", "seat")], None).await;
    assert!(
        matches!(
            appended,
            Err(AppendError::Busy(PostgresEventStoreError::Driver(_)))
        ),
        "{appended:?}"
    );
    let batch = [shipped(id(peer(0x74), 1), 1, event("Shipped", "seat"))];
    let ingested = ingest(&impatient, &[IngestGroup::new(&batch, &[])]).await;
    assert!(
        matches!(
            ingested,
            Err(IngestError::Busy(PostgresEventStoreError::Driver(_)))
        ),
        "{ingested:?}"
    );
    assert_eq!(rows(&store).await, 0);

    guarding.commit().await.expect("the guard ends");
    append(&impatient, &[event("Local", "seat")]).await;
    ingest(&impatient, &[IngestGroup::new(&batch, &[])])
        .await
        .expect("an ingest lands once nothing holds it up");
}

/// A database whose sessions default to a higher isolation level changes
/// nothing a caller sees.
///
/// Rejects a guard read on a snapshot older than its locks, and an ingest at
/// the session's level.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_higher_default_isolation_level_changes_no_answer() {
    let (_, schema) = named_store().await;
    for level in ["serializable", "repeatable\\ read"] {
        let store = store_with(&schema, ("default_transaction_isolation", level)).await;
        let tag = level.replace("\\ ", "-");
        let seat = [event("Reserved", &tag)];

        SendEventStore::append(&store, &seat, Some(&none_tagged(&tag)))
            .await
            .expect("the condition holds");
        let again = SendEventStore::append(&store, &seat, Some(&none_tagged(&tag))).await;
        assert!(
            matches!(again, Err(AppendError::ConditionViolated(_))),
            "{level}: {again:?}"
        );
        let batch = [shipped(
            id(peer(0x75), u64::try_from(level.len()).expect("small")),
            1,
            event("Shipped", &tag),
        )];
        ingest(&store, &[IngestGroup::new(&batch, &[])])
            .await
            .expect("an ingest lands");
    }
}

/// A batch with more types and tags than the server has locks to give each
/// writer lands, by waiting for every other writer instead of taking a lock per
/// name.
///
/// Rejects a lock per name without limit, which fails such a batch with the
/// server's "out of shared memory" and other sessions with it.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_batch_with_more_names_than_locks_waits_for_every_writer() {
    let (store, schema) = named_store().await;
    let impatient = store_with(&schema, ("lock_timeout", "50ms")).await;
    let wide: Vec<Event> = (0..PostgresEventStore::MAX_EVENTS_PER_BATCH)
        .map(|n| event("Wide", &n.to_string()))
        .collect();
    let mut other = store.pool().begin().await.expect("a transaction opens");
    other
        .execute("SELECT event_take_keys('{}', '{Unrelated}', '{}')")
        .await
        .expect("an unrelated writer takes its locks");

    let refused = SendEventStore::append(&impatient, &wide, None).await;
    assert!(matches!(refused, Err(AppendError::Busy(_))), "{refused:?}");

    other.commit().await.expect("the unrelated writer commits");
    append(&impatient, &wide).await;
}
