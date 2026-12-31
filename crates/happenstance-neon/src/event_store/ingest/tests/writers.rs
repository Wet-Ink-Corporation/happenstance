//! Writers beside each other, with the order they move in set by the test
//! (#587): what migration 5's functions promise a reader (ES-10) and an append
//! condition, on both write paths.
//!
//! Every interleaving here is forced and none is raced. A writer stops where a
//! trigger waits on an advisory lock, between its draw and its rows, which is
//! the window both defects lived in. No request here can hold a lock past its
//! own answer, so a gate is itself a request: one that takes the lock and does
//! not answer until the test says so.

use happenstance_core::{
    AppendCondition, AppendError, Event, EventStore, Query, QueryItem, SequencePosition, Tags,
};
use happenstance_sync::{IngestError, IngestGroup, IngestStore};
use tokio::task::JoinHandle;
use tokio::time::{Duration, sleep, timeout};

use super::endpoint::{LiveTransport, LiveTransportError, execute, live_store};
use super::{append, event, id, ingest, log, peer, rows, select, send, shipped};
use crate::config::{quote_ident, quote_literal};
use crate::error::NeonError;
use crate::event_store::{NeonEventStore, decode_body};
use crate::migration::{WRONG_ISOLATION_SQLSTATE, qualified_settled};
use crate::transport::{HttpResponse, IsolationLevel, SqlRequest, SqlStatement, SqlTransport};

type Store = NeonEventStore<LiveTransport>;

/// How long a step may take before the arrangement is called broken. Below the
/// transport's own bound, so a stuck gate names itself.
const DEADLINE: Duration = Duration::from_secs(20);

const FIRST: u8 = 1;
const SECOND: u8 = 2;

/// Another handle on `store`'s schema, for a task to own.
fn handle(store: &Store) -> Store {
    // Both are cheap: the transport's clones share a client, and a
    // configuration is three names.
    NeonEventStore::new(store.transport().clone(), store.config().clone())
}

/// `name` in `store`'s schema, quoted.
fn in_schema(store: &Store, name: &str) -> String {
    format!(
        "{}.{}",
        quote_ident(&store.config().schema),
        quote_ident(name)
    )
}

/// The gates of one schema, shut until each is opened.
struct Gates {
    first: JoinHandle<()>,
    second: JoinHandle<()>,
}

impl Gates {
    /// Shuts both, and stops any `INSERT` of an event typed `Gate<n>` at gate
    /// `n`.
    async fn shut(store: &Store) -> Self {
        let wait = in_schema(store, "wait_at_gate");
        let hold = in_schema(store, "hold_gate");
        let opened = in_schema(store, "opened");
        let event = store.config().qualified_event();
        let schema = quote_literal(&store.config().schema);
        let seconds = DEADLINE.as_secs();
        let install = vec![
            SqlStatement::new(format!("CREATE TABLE {opened} (gate integer)")),
            SqlStatement::new(format!(
                "CREATE FUNCTION {wait}() RETURNS trigger LANGUAGE plpgsql AS $gate$ BEGIN \
                 PERFORM pg_advisory_xact_lock_shared(\
                 hashtext(TG_TABLE_SCHEMA), substr(NEW.event_type, 5)::integer); \
                 RETURN NEW; END $gate$"
            )),
            SqlStatement::new(format!(
                "CREATE TRIGGER wait_at_gate BEFORE INSERT ON {event} FOR EACH ROW \
                 WHEN (NEW.event_type LIKE 'Gate%') EXECUTE FUNCTION {wait}()"
            )),
            SqlStatement::new(format!(
                "CREATE FUNCTION {hold}(held integer) RETURNS void LANGUAGE plpgsql AS $gate$ \
                 DECLARE until CONSTANT timestamptz := clock_timestamp() + interval '{seconds} s'; \
                 BEGIN PERFORM pg_advisory_xact_lock(hashtext({schema}), held); \
                 WHILE NOT EXISTS (SELECT 1 FROM {opened} WHERE gate = held) LOOP \
                 IF clock_timestamp() > until THEN RAISE 'gate % was never opened', held; END IF; \
                 PERFORM pg_sleep(0.005); END LOOP; END $gate$"
            )),
        ];
        execute(
            store.transport(),
            SqlRequest::batch(install, IsolationLevel::ReadCommitted),
            "the gates",
        )
        .await;
        let gates = Self {
            first: hold_gate(store, &hold, FIRST),
            second: hold_gate(store, &hold, SECOND),
        };
        for gate in [FIRST, SECOND] {
            until(store, &on_gate(store, gate, true)).await;
        }
        gates
    }

    /// Opens `gate`, and returns once nothing holds it.
    async fn open(&mut self, store: &Store, gate: u8) {
        let opened = in_schema(store, "opened");
        select(store, format!("INSERT INTO {opened} VALUES ({gate})")).await;
        let held = if gate == FIRST {
            &mut self.first
        } else {
            &mut self.second
        };
        held.await.expect("the gate's request finishes");
    }
}

/// Sends the request that is `gate`.
fn hold_gate(store: &Store, hold: &str, gate: u8) -> JoinHandle<()> {
    let transport = store.transport().clone();
    let statement = SqlStatement::new(format!("SELECT {hold}({gate})"));
    tokio::spawn(async move {
        execute(&transport, SqlRequest::single(statement), "a gate").await;
    })
}

/// Whether a session holds `gate`, or, not `granted`, waits at it.
fn on_gate(store: &Store, gate: u8, granted: bool) -> String {
    let schema = quote_literal(&store.config().schema);
    format!(
        "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE locktype = 'advisory' AND objsubid = 2 \
         AND classid::bigint = hashtext({schema})::bigint & 4294967295 \
         AND objid = {gate}::oid AND granted = {granted})::text AS held"
    )
}

/// Polls `query`, which answers whether something holds, until it does.
async fn until(store: &Store, query: &str) {
    let holds = async {
        while select(store, query.to_owned()).await.text(0, "held") != Some("true") {
            sleep(Duration::from_millis(5)).await;
        }
    };
    timeout(DEADLINE, holds)
        .await
        .unwrap_or_else(|_| panic!("a broken arrangement: this never held: {query}"));
}

/// Waits until a writer stands at `gate`, and so has drawn its positions.
async fn stopped_at(store: &Store, gate: u8) {
    until(store, &on_gate(store, gate, false)).await;
}

/// Waits until a writer waits for a type or tag, rather than for a gate.
async fn waiting_for_a_key(store: &Store) {
    let query = "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE locktype = 'advisory' \
                 AND objsubid = 1 AND NOT granted)::text AS held";
    until(store, query).await;
}

/// The positions a read shows.
async fn seen(store: &Store) -> Vec<SequencePosition> {
    log(store)
        .await
        .into_iter()
        .map(|held| held.position)
        .collect()
}

/// An append in a task of its own.
fn appending(
    store: &Store,
    event: Event,
    condition: Option<AppendCondition>,
) -> JoinHandle<Result<SequencePosition, AppendError<NeonError<LiveTransportError>>>> {
    let store = handle(store);
    tokio::spawn(async move { store.append(&[event], condition.as_ref()).await })
}

/// The condition that no event tagged `k:<tag>` is held.
fn none_tagged(tag: &str) -> AppendCondition {
    let tags = Tags::from_pairs([("k", tag)]).expect("a valid tag");
    AppendCondition::new(Query::from_item(
        QueryItem::tagged(tags).expect("a tag constrains an item"),
    ))
}

/// Makes every wait for a type or tag give up quickly, as a deployment's
/// `lock_timeout` would.
async fn impatient(store: &Store) {
    let take_keys = in_schema(store, "event_take_keys");
    select(
        store,
        format!("ALTER FUNCTION {take_keys}(text[], text[], text[]) SET lock_timeout = '50ms'"),
    )
    .await;
}

/// The frontier's question has the right answer wherever the 32-bit counter
/// stands, and for a row written before it last wrapped.
///
/// Rejects comparing two ids by `age`, or by any order that wraps: a row two
/// billion transactions old then counts as unfinished, and a log not written to
/// since reads as empty.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_row_is_settled_whatever_the_wrap() {
    let store = live_store().await;
    let settled_fn = qualified_settled(store.config());
    for (written, seen, settled) in [
        // Below the oldest running transaction, at it, and between it and the
        // newest, running or not.
        ("99", "100:110:100,105", "true"),
        ("100", "100:110:100,105", "false"),
        ("104", "100:110:100,105", "false"),
        ("109", "100:110:100,105", "false"),
        // Nothing is running, so everything visible is settled.
        ("99", "100:100:", "true"),
        // Older than half the counter, so written before it wrapped.
        ("2147483900", "100:110:100", "true"),
        ("4294967295", "100:110:100", "true"),
        ("730", "2900000000:2900000001:2900000000", "true"),
        // The running ones lie across the wrap.
        ("4294967289", "4294967290:4294967300:4294967290", "true"),
        ("4294967290", "4294967290:4294967300:4294967290", "false"),
        ("3", "4294967290:4294967300:4294967290", "false"),
        // Later turns of the counter.
        ("99", "12884901988:12884901998:12884901988", "true"),
        ("100", "12884901988:12884901998:12884901988", "false"),
    ] {
        let answer = select(
            &store,
            format!(
                "SELECT {settled_fn}('{written}'::xid, '{seen}'::pg_snapshot)::text AS settled"
            ),
        )
        .await;
        assert_eq!(
            answer.text(0, "settled"),
            Some(settled),
            "{written} under {seen}"
        );
    }
}

/// Every row is written under an id newer than the one its transaction took
/// before it drew, on both write paths and after an ingested group is stamped.
///
/// Rejects an insert outside the subtransaction, and a stamp outside it: either
/// puts the first id on the row, and the frontier may then pass it early.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn every_row_carries_an_id_newer_than_its_draw() {
    let store = live_store().await;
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
    // `age` counts back from now, so the newer id has the lower age.
    let under_the_first_id = select(
        &store,
        format!(
            "SELECT count(*)::text AS n FROM {} WHERE age(xmin) >= \
             age(((xact_id::text::numeric % 4294967296)::text)::xid)",
            store.config().qualified_event()
        ),
    )
    .await;
    assert_eq!(under_the_first_id.text(0, "n"), Some("0"));
}

/// A reader is not shown a position while a writer that drew a lower one has
/// yet to commit (#570), using nothing but two ordinary appends.
///
/// Rejects a frontier at the highest committed position. The next test holds the
/// two ids in the order that defeats a frontier on a row's first one, and
/// `a_draw_leaves_its_writer_with_a_transaction_id` rejects a draw without one:
/// here the stopped `INSERT` may have taken an id of its own.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_stopped_append_hides_what_lands_above_it() {
    let store = live_store().await;
    let mut gates = Gates::shut(&store).await;
    let lower = appending(&store, event("Gate1", "lower"), None);
    stopped_at(&store, FIRST).await;

    let upper = append(&store, &[event("Local", "upper")]).await;
    let early = seen(&store).await;

    gates.open(&store, FIRST).await;
    let lower = lower
        .await
        .expect("the stopped task finishes")
        .expect("the stopped append lands");
    assert!(lower < upper, "a broken arrangement: {lower} drew second");
    assert_eq!(early, [], "{upper} was shown before {lower} landed");
    assert_eq!(seen(&store).await, [lower, upper]);
}

/// As above, with the ids taken in the order that defeats a frontier that only
/// asks whether a row's transaction is older than every running one.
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
    let store = live_store().await;
    let mut gates = Gates::shut(&store).await;
    let mut statements = vec![
        SqlStatement::new("SELECT pg_current_xact_id()"),
        SqlStatement::new(format!(
            "SELECT pg_advisory_xact_lock_shared(hashtext({}), {SECOND})",
            quote_literal(&store.config().schema)
        )),
        store.append_statement(&[event("Local", "upper")], None),
    ];
    if restamped {
        statements.push(SqlStatement::new(format!(
            "UPDATE {} SET recorded_at = 1 WHERE event_type = 'Local'",
            store.config().qualified_event()
        )));
    }
    let upper = tokio::spawn({
        let store = handle(&store);
        async move { send(&store, statements).await }
    });
    stopped_at(&store, SECOND).await;
    let lower = appending(&store, event("Gate1", "lower"), None);
    stopped_at(&store, FIRST).await;

    gates.open(&store, SECOND).await;
    let upper = upper.await.expect("the upper writer's task finishes");
    assert!(upper.is_success(), "{upper:?}");
    assert_eq!(rows(&store).await, 1, "the upper writer committed");
    let early = seen(&store).await;

    gates.open(&store, FIRST).await;
    let lower = lower
        .await
        .expect("the lower writer's task finishes")
        .expect("the lower writer commits");
    let after = seen(&store).await;
    assert_eq!(after.len(), 2, "both are shown once both have committed");
    assert_eq!(after.first(), Some(&lower), "and the lower one is beneath");
    !early.is_empty()
}

/// See [`upper_row_shown_early`].
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_row_is_not_shown_while_a_writer_holds_a_position_beneath_it() {
    assert!(!upper_row_shown_early(false).await);
}

/// The warning in migration 5, demonstrated: the same row, updated once more
/// outside its subtransaction, is shown early. If this ever fails, the warning
/// is wrong and the subtransaction may not be needed.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn an_update_outside_the_subtransaction_shows_a_row_early() {
    assert!(upper_row_shown_early(true).await);
}

/// An ingest of two groups, stopped in the first while another writer draws and
/// stops, commits without showing a reader anything above that writer's
/// position.
///
/// Rejects an ingest that draws as it writes: its second group would draw above
/// the other writer and be written under an id taken below it, so a reader
/// would see it and never come back for the event beneath.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn an_ingest_of_two_groups_hides_no_event_drawn_between_them() {
    let store = live_store().await;
    let mut gates = Gates::shut(&store).await;
    let ingesting = tokio::spawn({
        let store = handle(&store);
        async move {
            let from = peer(0x72);
            let one = [shipped(id(from, 1), 1, event("Gate1", "one"))];
            let two = [shipped(id(from, 2), 2, event("Shipped", "two"))];
            let compensation = [event("Compensated", "two")];
            store
                .ingest(&[
                    IngestGroup::new(&one, &[]),
                    IngestGroup::new(&two, &compensation),
                ])
                .await
        }
    });
    stopped_at(&store, FIRST).await;
    let between = appending(&store, event("Gate2", "between"), None);
    stopped_at(&store, SECOND).await;

    gates.open(&store, FIRST).await;
    ingesting
        .await
        .expect("the ingest's task finishes")
        .expect("both groups land");
    let highest = seen(&store).await.last().copied();

    gates.open(&store, SECOND).await;
    let between = between
        .await
        .expect("the append's task finishes")
        .expect("the append commits");
    assert!(
        highest.is_none_or(|highest| between > highest),
        "{between} landed beneath {highest:?}, which a reader had already seen"
    );
    assert_eq!(seen(&store).await.len(), 4, "every event is shown now");
}

/// A guard waits for an append that could break it, and is then judged against
/// what that append committed (#571). The writer asks for no condition, so the
/// guard is all that can notice.
///
/// Rejects a guard decided by isolation level, which only another transaction
/// at that level takes part in: both would commit.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_guard_waits_for_an_append_that_could_break_it() {
    let store = live_store().await;
    let mut gates = Gates::shut(&store).await;
    let writing = appending(&store, event("Gate1", "seat"), None);
    stopped_at(&store, FIRST).await;
    let guarded = appending(&store, event("Reserved", "seat"), Some(none_tagged("seat")));
    waiting_for_a_key(&store).await;

    gates.open(&store, FIRST).await;
    writing
        .await
        .expect("the writer's task finishes")
        .expect("the unconditional append lands");
    let answer = guarded.await.expect("the guarded task finishes");

    assert!(
        matches!(answer, Err(AppendError::ConditionViolated(_))),
        "{answer:?}"
    );
    assert_eq!(rows(&store).await, 1);
}

/// The same for an ingest (#571), which asks for no condition by definition.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_guard_waits_for_an_ingest_that_could_break_it() {
    let store = live_store().await;
    let mut gates = Gates::shut(&store).await;
    let writing = tokio::spawn({
        let store = handle(&store);
        async move {
            let batch = [shipped(id(peer(0x73), 1), 1, event("Gate1", "seat"))];
            store.ingest(&[IngestGroup::new(&batch, &[])]).await
        }
    });
    stopped_at(&store, FIRST).await;
    // This one names only types, the writer's last: rejects a guard that locks
    // the first of the types it names.
    let types = QueryItem::of_types(["Absent", "Gate1"]).expect("two valid types");
    let condition = AppendCondition::new(Query::from_item(types));
    let guarded = appending(&store, event("Reserved", "seat"), Some(condition));
    waiting_for_a_key(&store).await;

    gates.open(&store, FIRST).await;
    writing
        .await
        .expect("the writer's task finishes")
        .expect("the ingest lands");
    let answer = guarded.await.expect("the guarded task finishes");

    assert!(
        matches!(answer, Err(AppendError::ConditionViolated(_))),
        "{answer:?}"
    );
    assert_eq!(rows(&store).await, 1);
}

/// No draw has another's positions inside it, however many draw at once.
///
/// The frontier is a position, and a batch with another writer's position inside
/// it could be read in part (ES-18): that writer's row settles first, and shows
/// the rows beneath it only.
///
/// Raced and not forced, because nothing can be made to stop between two calls
/// of `nextval` in one statement. Each draw here is long enough that drawing
/// without the lock fails every time it has been tried.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_draw_is_one_run_of_positions() {
    let store = live_store().await;
    let draw = in_schema(&store, "event_draw");
    let drawing: Vec<_> = [500, 500, 500, 1]
        .into_iter()
        .map(|wanted| {
            let store = handle(&store);
            let sql = format!(
                "SELECT bool_and(drawn[{wanted}] - drawn[1] = {wanted} - 1)::text AS whole \
                 FROM (SELECT {draw}({wanted}) AS drawn FROM generate_series(1, 20)) AS draws"
            );
            tokio::spawn(async move { select(&store, sql).await })
        })
        .collect();
    for draws in drawing {
        let answer = draws.await.expect("a drawing task finishes");
        assert_eq!(answer.text(0, "whole"), Some("true"));
    }
}

/// A writer has a transaction id from the moment it draws, which is what lets a
/// reader see that it is there (#570).
///
/// Rejects leaving the id to `nextval`, which takes one only when it logs the
/// sequence: on its first call, and then on one in every 32. The draw before
/// the measured one spends that call.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_draw_leaves_its_writer_with_a_transaction_id() {
    let store = live_store().await;
    let draw = in_schema(&store, "event_draw");
    select(&store, format!("SELECT {draw}(1)::text AS warmed")).await;

    // A comparison and not a list, so the draw runs before the id is asked for.
    let answer = select(
        &store,
        format!(
            "SELECT CASE WHEN cardinality({draw}(1)) = 1 \
             THEN (pg_current_xact_id_if_assigned() IS NOT NULL)::text END AS assigned"
        ),
    )
    .await;
    assert_eq!(
        answer.text(0, "assigned"),
        Some("true"),
        "a writer drew, and no reader can tell"
    );
}

/// A draw that is cut into even when it is made alone fails, and does not hand
/// back positions with another writer's among them.
///
/// Rejects trusting the second draw. The library cannot cut into it, so the
/// sequence is given a step here, which looks the same to a draw.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_draw_that_cannot_be_one_run_fails() {
    let store = live_store().await;
    let sequence = in_schema(&store, "event_position_seq");
    let draw = in_schema(&store, "event_draw");
    select(&store, format!("ALTER SEQUENCE {sequence} INCREMENT BY 2")).await;

    let statement = SqlStatement::new(format!("SELECT {draw}(2)::text AS drawn"));
    let refused = send(&store, vec![statement]).await;
    match decode_body::<LiveTransportError>(&refused, usize::MAX) {
        Err(NeonError::Sql(sql)) => assert_eq!(sql.code.as_deref(), Some("55000")),
        other => panic!("a cut draw was handed back: {other:?}"),
    }
}

/// Writers that share no guard do not wait for each other, whatever types and
/// tags they have in common, and a guard on another tag waits for neither.
///
/// Rejects exclusive locks for writers, and one lock for every guard.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_stopped_writer_holds_up_only_a_guard_that_could_see_it() {
    let store = live_store().await;
    let mut gates = Gates::shut(&store).await;
    let stopped = appending(&store, event("Gate1", "seat"), None);
    stopped_at(&store, FIRST).await;

    timeout(DEADLINE, async {
        append(&store, &[event("Local", "seat")]).await;
        store
            .append(&[event("Local", "other")], Some(&none_tagged("other")))
            .await
            .expect("a guard on another tag holds");
    })
    .await
    .expect("neither writer waits for the stopped one");

    gates.open(&store, FIRST).await;
    stopped
        .await
        .expect("the stopped task finishes")
        .expect("the stopped append lands");
}

/// `lock_timeout` running out is busy on both paths, and writes nothing.
///
/// Rejects reporting it as a failure of the store, which a caller stops on.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_lock_timeout_is_busy() {
    let store = live_store().await;
    let mut gates = Gates::shut(&store).await;
    // Holds the guard's lock on `k:seat` until its gate opens.
    let guarding = appending(&store, event("Gate1", "held"), Some(none_tagged("seat")));
    stopped_at(&store, FIRST).await;
    impatient(&store).await;

    let seat = [event("Local", "seat")];
    let appended = store.append(&seat, None).await;
    assert!(
        matches!(appended, Err(AppendError::Busy(NeonError::Sql(_)))),
        "{appended:?}"
    );
    let batch = [shipped(id(peer(0x74), 1), 1, event("Shipped", "seat"))];
    let ingested = ingest(&store, &[IngestGroup::new(&batch, &[])]).await;
    assert!(
        matches!(ingested, Err(IngestError::Busy(NeonError::Sql(_)))),
        "{ingested:?}"
    );
    assert_eq!(rows(&store).await, 0);

    gates.open(&store, FIRST).await;
    guarding
        .await
        .expect("the guard's task finishes")
        .expect("the guard's append lands");
    append(&store, &seat).await;
    ingest(&store, &[IngestGroup::new(&batch, &[])])
        .await
        .expect("an ingest lands once nothing holds it up");
}

/// A batch with more types and tags than the server has locks to give each
/// writer lands, by waiting for every other writer instead of taking a lock per
/// name.
///
/// Rejects a lock per name without limit, which can fail such a batch with the
/// server's "out of shared memory", and other sessions with it.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_batch_with_more_names_than_locks_waits_for_every_writer() {
    let store = live_store().await;
    let limit = select(
        &store,
        "SELECT current_setting('max_locks_per_transaction') AS n".to_owned(),
    )
    .await;
    let limit: usize = limit
        .text(0, "n")
        .and_then(|n| n.parse().ok())
        .expect("a setting is a number");
    let wide: Vec<Event> = (0..Store::MAX_EVENTS_PER_BATCH)
        .map(|n| event("Wide", &n.to_string()))
        .collect();
    assert!(
        wide.len() > limit / 2,
        "a broken arrangement: {limit} locks"
    );
    let mut gates = Gates::shut(&store).await;
    let other = appending(&store, event("Gate1", "unrelated"), None);
    stopped_at(&store, FIRST).await;
    impatient(&store).await;

    let refused = store.append(&wide, None).await;
    assert!(matches!(refused, Err(AppendError::Busy(_))), "{refused:?}");

    gates.open(&store, FIRST).await;
    other
        .await
        .expect("the other task finishes")
        .expect("the unrelated append lands");
    append(&store, &wide).await;
}

/// A session whose default isolation level is `SERIALIZABLE`: a request of one
/// statement, which names no level, runs at that one.
#[derive(Debug)]
struct Elevated(LiveTransport);

impl SqlTransport for Elevated {
    type Error = LiveTransportError;

    fn round_trip(
        &self,
        request: SqlRequest,
    ) -> impl Future<Output = Result<HttpResponse, Self::Error>> {
        let request = match request.statements.as_slice() {
            [only] if !request.read_only => SqlRequest::batch(
                // The request is rebuilt, so its statement is copied into it.
                vec![SqlStatement::new("SELECT 1"), only.clone()],
                IsolationLevel::Serializable,
            ),
            _ => request,
        };
        self.0.round_trip(request)
    }

    fn reads_settled(&self) -> impl Future<Output = ()> {
        self.0.reads_settled()
    }
}

/// A database whose sessions default to a higher isolation level changes
/// nothing a caller sees.
///
/// Rejects a guard read on a snapshot older than its locks, and an append that
/// fails for good there.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_higher_default_isolation_level_changes_no_answer() {
    let plain = live_store().await;
    let seat = [event("Reserved", "seat")];
    let condition = none_tagged("seat");
    let refused = plain
        .transport()
        .round_trip(SqlRequest::batch(
            vec![
                SqlStatement::new("SELECT 1"),
                plain.append_statement(&seat, Some(&condition)),
            ],
            IsolationLevel::RepeatableRead,
        ))
        .await
        .expect("the endpoint answers");
    match decode_body::<LiveTransportError>(&refused, usize::MAX) {
        Err(NeonError::Sql(sql)) => {
            assert_eq!(sql.code.as_deref(), Some(WRONG_ISOLATION_SQLSTATE));
        }
        other => panic!("a guard was read on an old snapshot: {other:?}"),
    }

    let store = NeonEventStore::new(Elevated(plain.transport().clone()), plain.config().clone());
    store
        .append(&seat, Some(&condition))
        .await
        .expect("the condition holds");
    let again = store.append(&seat, Some(&condition)).await;
    assert!(
        matches!(again, Err(AppendError::ConditionViolated(_))),
        "{again:?}"
    );
    assert_eq!(rows(&plain).await, 1);
}
