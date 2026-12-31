//! The live-Neon fixtures, and the schema-per-instance isolation they rest on.
//!
//! # Why this is `support/mod.rs` and not `support.rs`
//!
//! Cargo compiles every file directly under `tests/` as its own test binary. A
//! `tests/support.rs` would therefore be built, linked and run as a target of its
//! own — one that contains no `#[test]` and so reports success having executed
//! nothing.
//!
//! # Isolation is one schema per instance, and there was no second option
//!
//! `happenstance-postgres` gets one schema per fixture instance and then points a
//! pool's `search_path` at it, so its statements stay unqualified. Neither half
//! is available here. There is no session to hold a `SET` in, and the `/sql`
//! proxy **discards** `options=-c search_path=…` from the connection string —
//! measured, `SHOW search_path` still answers `"$user", public` with the option
//! present. A `SET LOCAL` prepended to each request would work and would make
//! every read a two-statement batch, destroying the one-statement-per-read
//! property ES-11 rests on here.
//!
//! So isolation is bought entirely by [`NeonConfig::with_schema`] and the
//! adapter qualifying every identifier it emits. `no_statement_leaves_a_name_
//! unqualified` in `src/event_store.rs` is the test that keeps it true, because
//! the failure is invisible until two fixture instances run at once.
//!
//! # Schemas are swept, not leaked
//!
//! A Neon branch is not a container that gets thrown away, and one run of the
//! event-store family creates around ninety schemas. Each name carries the second
//! it was minted in, and the first fixture in a process drops every
//! fixture-shaped schema older than [`SWEEP_AFTER_SECONDS`]. An age threshold rather than
//! "everything that is not mine": two test binaries run concurrently under one
//! `cargo test`, with different process ids, and a sweep keyed on the pid would
//! have each of them delete the other's schemas mid-run.

#![allow(dead_code)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use happenstance_neon::event_store::NeonEventStore;
use happenstance_neon::{NeonConfig, SqlRequest, SqlStatement, SqlTransport, migration};
#[cfg(all(feature = "projection-store", feature = "conformance"))]
use happenstance_testkit::Reopened;
use happenstance_testkit::{Armed, Capability, Fixture, Removed, Settled};
use tokio::sync::OnceCell;

pub(crate) mod transport;

use transport::HyperTransport;

/// How old a fixture schema must be before the sweep drops it, in seconds.
///
/// One hour is far longer than any run of this suite and far shorter than the
/// interval between them. It is a threshold rather than a pid check for the
/// reason the module docs give: two binaries run concurrently.
///
/// Seconds rather than a `Duration` because the comparison is against the
/// second a schema name carries, and a `Duration` would be converted straight
/// back.
const SWEEP_AFTER_SECONDS: u64 = 60 * 60;

/// The sweep, run once per process before the first migration.
static SWEPT: OnceCell<()> = OnceCell::const_new();

/// A live event store over one isolated schema.
///
/// One instance is one backing store, which is CLAUDE.md's fixture rule and
/// `two_fixture_instances_observe_none_of_each_others_appends`'s subject.
#[derive(Debug)]
pub(crate) struct NeonFixture {
    config: NeonConfig,
    migrated: OnceCell<()>,
}

impl NeonFixture {
    /// Mints a fresh, empty schema name for this instance.
    ///
    /// Nothing reaches the endpoint here: `new()` is synchronous because the
    /// macro calls it in expression position, and every fixture instance would
    /// otherwise pay a round trip whether or not its rule ever connects. The
    /// schema is created by migration 1 on the first [`connect`](Fixture::connect).
    pub(crate) fn new() -> Self {
        Self {
            config: NeonConfig::default().with_schema(mint_schema("hs")),
            migrated: OnceCell::const_new(),
        }
    }

    /// The schema this instance owns, for a test that addresses it directly.
    pub(crate) fn schema(&self) -> &str {
        &self.config.schema
    }

    /// This instance's configuration, for a test that needs to build its own
    /// statements against the same tables.
    pub(crate) fn config(&self) -> &NeonConfig {
        &self.config
    }

    /// Applies the event log's migrations into this instance's schema, once.
    async fn migrate(&self) {
        self.migrated
            .get_or_init(|| async {
                sweep_once().await;
                execute(
                    migration::event_log_request(&self.config),
                    "the event log's migrations",
                    self.schema(),
                )
                .await;
            })
            .await;
    }
}

impl Fixture for NeonFixture {
    type Store = NeonEventStore<HyperTransport>;

    /// A second handle is a second store over the same schema, and the endpoint
    /// makes that trivially honest: there is no connection to share, so two
    /// handles are two independent request streams onto one set of tables. It is
    /// the only MUST among the capabilities.
    const SECOND_HANDLE: Capability = Capability::SUPPORTED;

    /// Supported, and answered on the merits rather than conveniently.
    ///
    /// This adapter holds **no** process-level state at all — no pool, no
    /// connection, no cache — so "discard every handle's state and open a new
    /// one" is already what happens between any two requests. The schema outlives
    /// every handle opened onto it, so a fresh `connect()` observes exactly what
    /// was committed. What [`reopen`](Fixture::reopen) must not do is drop and
    /// recreate the schema, which would make `acknowledged_writes_survive_a_reopen`
    /// pass by making it vacuous.
    const REOPEN: Capability = Capability::SUPPORTED;

    /// **Declined**, inherited from the mechanism rather than from the
    /// transport.
    ///
    /// This adapter stops at the same frontier as `happenstance-postgres`,
    /// because it is the same server reached through a proxy, so the frontier
    /// behaves identically and for identical reasons.
    /// It is worth separating from ES-11, this crate's *other* visibility
    /// question: ES-11 is about ordering two independent HTTP requests, which the
    /// **transport's** read-settlement fence buys; this is about the frontier,
    /// and would hold over a direct connection too.
    const READ_YOUR_OWN_WRITES: Capability = Capability::declined(
        "the endpoint is PostgreSQL, so reads stop at the same frontier the \
         direct adapter uses: an append this caller was just told succeeded is \
         not visible to it until every transaction open anywhere on the server \
         when it committed has ended. Distinct from ES-11, which is about \
         transport ordering, not visibility, and which the transport's fence buys.",
    );
    // The named rules that read back their own writes still run: each settles
    // first (CF-42), and `settle_frontier` below waits for the frontier.

    /// Supported, and armed for real.
    ///
    /// An `AFTER INSERT` trigger counts rows within the statement and raises on
    /// the `after + 1`-th. It works precisely because this adapter inserts a batch
    /// as **one** multi-row statement: the raise aborts that statement, which
    /// aborts the endpoint's implicit transaction, which is the atomic unit
    /// `append` promises.
    ///
    /// The counter is `set_config(…, true)` — **transaction-local**, and that is
    /// the one line where copying `happenstance-postgres`'s trigger verbatim
    /// would have been wrong. Its `false` is session-level, which is safe behind a
    /// pool that hands a session to one test at a time; the `/sql` proxy pools
    /// backends across unrelated requests, so a session GUC set inside one
    /// request can persist onto a backend a later request reuses and arm or
    /// mis-arm an append in a rule running in parallel. Transaction-local is also
    /// strictly more correct: the counter resets per round trip, which is exactly
    /// the "fires once" semantics `arm_mid_batch_fault` states. Verified against
    /// the live endpoint — a four-row batch aborts and leaves zero rows, and a
    /// two-row batch immediately afterwards commits.
    const MID_BATCH_FAULT: Capability = Capability::SUPPORTED;

    /// Supported, and armed for real.
    ///
    /// The `event` relation is renamed aside and replaced by a view over it whose
    /// `WHERE` calls a function that raises above a threshold, so the read plans
    /// and opens normally and the raise arrives while the server is producing
    /// rows. The stream then yields an `Err` **item** on its first poll rather
    /// than ending, which is the one thing
    /// `arming_a_read_fault_makes_the_stream_yield_an_error` requires.
    ///
    /// # Where inside the read it fires, and the divergence worth stating
    ///
    /// This adapter has exactly one round trip per read and no cursor, so "part
    /// way through" is not a place that exists here: the whole result set either
    /// arrives or does not. The capability's own words allow that — "where inside
    /// the read it fires is the adapter's business — first poll, page boundary,
    /// mid-page" — and declining would be the dishonest answer, because the store
    /// demonstrably does **not** absorb the fault.
    ///
    /// The contract says the fault "fires once". The rename fires for the life of
    /// this fixture instance, which is one rule, so the two coincide on every run
    /// the suite makes. Saying so here rather than letting the next reader
    /// discover it is the whole point of writing it down: the divergence is real
    /// and it is unobservable, and those are different facts.
    const READ_FAULT: Capability = Capability::SUPPORTED;

    /// **Supported**, by making the frontier of this instance's schema answer as
    /// it would if a transaction had been open since the arming. The row is
    /// really committed and held, and the read path really runs its predicate:
    /// what is injected is one conjunct in the function that predicate calls.
    ///
    /// `happenstance-postgres`'s fixture opens that transaction. This transport
    /// cannot: one-shot HTTP leaves nothing open across requests. And the
    /// frontier is server-wide, so a real one would stall every sibling rule's
    /// reads for as long as it lasted.
    const HELD_ABOVE_FRONTIER: Capability = Capability::SUPPORTED;

    /// Mirrored from the adapter's own constants, never restated as literals. A
    /// number restated here is a number that drifts from the one `append`
    /// enforces, and the rule checks the fixture's copy — so the drift would show
    /// up as a conformance failure blaming the adapter.
    const MAX_EVENT_DATA_LEN: Option<usize> =
        Some(NeonEventStore::<HyperTransport>::MAX_EVENT_DATA_LEN);
    const MAX_TAGS_PER_EVENT: Option<usize> =
        Some(NeonEventStore::<HyperTransport>::MAX_TAGS_PER_EVENT);
    const MAX_EVENTS_PER_BATCH: Option<usize> =
        Some(NeonEventStore::<HyperTransport>::MAX_EVENTS_PER_BATCH);

    async fn connect(&self) -> Self::Store {
        self.migrate().await;
        NeonEventStore::new(HyperTransport::shared(), self.config.clone())
    }

    async fn arm_mid_batch_fault(&self, after: usize) {
        self.migrate().await;
        let threshold = i64::try_from(after).unwrap_or(i64::MAX) + 1;
        let schema = happenstance_neon::config::quote_ident(self.schema());
        let statements = vec![
            SqlStatement::new(format!(
                "CREATE OR REPLACE FUNCTION {schema}.mid_batch_fault() RETURNS trigger AS \
                 $fn$ DECLARE seen bigint; BEGIN \
                 seen := coalesce(nullif(current_setting('hs.fault_seen', true), ''), '0')::bigint + 1; \
                 PERFORM set_config('hs.fault_seen', seen::text, true); \
                 IF seen = {threshold} THEN RAISE EXCEPTION 'the fixture armed a mid-batch fault'; END IF; \
                 RETURN NEW; END $fn$ LANGUAGE plpgsql"
            )),
            SqlStatement::new(format!(
                "DROP TRIGGER IF EXISTS mid_batch_fault_trigger ON {}",
                self.config.qualified_event()
            )),
            SqlStatement::new(format!(
                "CREATE TRIGGER mid_batch_fault_trigger AFTER INSERT ON {} \
                 FOR EACH ROW EXECUTE FUNCTION {schema}.mid_batch_fault()",
                self.config.qualified_event()
            )),
        ];
        execute(
            SqlRequest::batch(statements, happenstance_neon::IsolationLevel::ReadCommitted),
            "the mid-batch fault",
            self.schema(),
        )
        .await;
    }

    async fn arm_read_fault(&self) {
        self.migrate().await;
        let schema = happenstance_neon::config::quote_ident(self.schema());
        let event = self.config.qualified_event();
        let statements = vec![
            SqlStatement::new(format!(
                "CREATE OR REPLACE FUNCTION {schema}.read_fault_guard(p bigint) RETURNS boolean AS \
                 $guard$ BEGIN \
                 IF p > 2 THEN RAISE EXCEPTION 'the fixture armed a read fault'; END IF; \
                 RETURN true; END $guard$ LANGUAGE plpgsql"
            )),
            // Reversible and destroys nothing: the rows stay in
            // `event_read_fault_source` and the view reads them. Guarded on
            // `to_regclass` so that arming twice on one instance is a no-op
            // rather than an error. `xmin` is named because `*` leaves system
            // columns out, and the frontier reads it.
            SqlStatement::new(format!(
                "DO $arm$ BEGIN \
                 IF to_regclass('{}.event_read_fault_source') IS NULL THEN \
                 ALTER TABLE {event} RENAME TO event_read_fault_source; \
                 CREATE VIEW {event} AS SELECT *, xmin FROM {schema}.event_read_fault_source \
                 WHERE {schema}.read_fault_guard(position); \
                 END IF; END $arm$",
                self.schema().replace('\'', "''")
            )),
        ];
        execute(
            SqlRequest::batch(statements, happenstance_neon::IsolationLevel::ReadCommitted),
            "the read fault",
            self.schema(),
        )
        .await;
    }

    /// Wraps the function the frontier asks, so that it also refuses every row
    /// whose `xmin` is not older than the arming's own transaction id.
    ///
    /// That is what a transaction open since the arming does to its answer, and
    /// no more: a row from before stays as settled as it was. `xmin` is 32 bits
    /// and wraps, so "older" is asked modulo 2^32.
    ///
    /// Arming twice on one instance is a no-op rather than an error.
    async fn arm_held_above_frontier(&self) -> Armed {
        self.migrate().await;
        let schema = happenstance_neon::config::quote_ident(self.schema());
        let settled = format!("{schema}.event_settled");
        execute(
            SqlRequest::single(SqlStatement::new(format!(
                "DO $arm$ BEGIN \
                 IF to_regprocedure('{settled}_unheld(xid, pg_snapshot)') IS NULL THEN \
                 ALTER FUNCTION {settled}(xid, pg_snapshot) RENAME TO event_settled_unheld; \
                 EXECUTE format('CREATE FUNCTION {settled}(written xid, seen pg_snapshot) \
                 RETURNS boolean LANGUAGE sql IMMUTABLE AS $held$ \
                 SELECT {settled}_unheld(written, seen) \
                 AND mod(4294967296 + written::text::bigint - %s, 4294967296) >= 2147483648 \
                 $held$', mod(pg_current_xact_id()::text::bigint, 4294967296)); \
                 END IF; END $arm$"
            ))),
            "the held-above-the-frontier staging",
            self.schema(),
        )
        .await;
        Armed::Staged
    }

    /// Waits until every row this instance's schema holds is below the
    /// visibility frontier, so the next `read` or `head` shows all of them.
    ///
    /// `happenstance-postgres`'s settle, schema-qualified and one request per
    /// probe: no row in this schema's `event` above the highest settled one,
    /// which is the read path's own predicate negated. The frontier never moves
    /// backward, so a row below it for the probe is below it for every later
    /// read. The probe repeats with a doubling pause, from 1 ms to 100 ms, here
    /// rather than in the rule because CF-33 forbids a rule to wait.
    ///
    /// # Settling after arming does not succeed
    ///
    /// After [`arm_held_above_frontier`](Fixture::arm_held_above_frontier) no
    /// later append settles, so a settle would reach the deadline below. After
    /// [`arm_read_fault`](Fixture::arm_read_fault) the probe reads the faulting
    /// view, whose `read_fault_guard` raises on any row it evaluates at a
    /// position above 2. So the probe errors at once rather than waiting out the
    /// deadline, and the settle panics naming it. No rule settles after either.
    ///
    /// # Panics
    ///
    /// When the frontier has not passed every row after [`SETTLE_DEADLINE`], or
    /// the endpoint cannot answer the probe. The message names the probe.
    async fn settle_frontier(&self) -> Settled {
        self.migrate().await;
        let probe = format!(
            "SELECT (NOT EXISTS (SELECT 1 FROM {event} WHERE position > coalesce(\
             (SELECT position FROM {event} \
             WHERE {schema}.event_settled(xmin, pg_current_snapshot()) \
             ORDER BY position DESC LIMIT 1), 0)))::text AS visible",
            event = self.config.qualified_event(),
            schema = happenstance_neon::config::quote_ident(self.schema()),
        );
        let settled = async {
            let mut pause = SETTLE_FIRST_PAUSE;
            loop {
                if settle_probe(&probe).await {
                    return Settled::Visible;
                }
                tokio::time::sleep(pause).await;
                pause = pause.saturating_mul(2).min(SETTLE_PAUSE_CEILING);
            }
        };
        tokio::time::timeout(SETTLE_DEADLINE, settled)
            .await
            .unwrap_or_else(|_elapsed| {
                panic!(
                    "the visibility frontier did not pass schema `{}`'s rows within \
                     {SETTLE_DEADLINE:?}: `{probe}` still answered false. A transaction \
                     open on the server holds the frontier back, or a rule settled after \
                     arming a held row.",
                    self.schema()
                )
            })
    }

    async fn reopen(&self) {
        // Nothing to do, and that is the honest implementation rather than a
        // convenient one. This adapter holds no connection, no pool and no cache,
        // so there is no process-level state a new handle would not discard by
        // construction — every request already authenticates and routes on its
        // own. What `reopen` must NOT do is drop and recreate the schema: that
        // would make `acknowledged_writes_survive_a_reopen` pass by making it
        // vacuous, which is the trap `happenstance-sqlite`'s fixture documents at
        // the equivalent line.
    }

    /// Supported: a raw `DELETE` on this instance's `event` table reaches the
    /// store's own storage, which is what a retention job does.
    ///
    /// # Same store, and the allocator survives it
    ///
    /// The migration is `happenstance-postgres`'s, templated, so positions come
    /// from a sequence that never rewinds on `DELETE`, and `store_meta` keeps
    /// the `StoreId`. Never `TRUNCATE … RESTART IDENTITY`, which rewinds the
    /// sequence it owns. A Neon branch reset rewinds the whole database under
    /// the **same** `StoreId`, which is a different store (VT-6) and the open
    /// question `kb-open-question-postgres-neon-store-id-no-restore-001`
    /// records, not a removal.
    const REMOVAL: Capability = Capability::SUPPORTED;

    /// Deletes the named rows in one statement, one round trip, schema
    /// qualified because this transport has no `search_path`.
    ///
    /// The positions travel as one text parameter in Postgres array syntax,
    /// cast to `bigint[]` on the server, which is how this adapter's own
    /// statements pass a number: as text with a cast.
    ///
    /// # Panics
    ///
    /// On any failure to reach the endpoint, and when the endpoint reports a
    /// row count other than the number of distinct positions named: the rule
    /// names only positions it appended, so either is a broken test
    /// environment.
    // The path is spelled out rather than imported, so that the lines above
    // keep the numbers the knowledge base cites.
    async fn remove_outside_port(
        &self,
        positions: &[happenstance_core::SequencePosition],
    ) -> Removed {
        self.migrate().await;
        let mut distinct: Vec<u64> = positions.iter().map(|position| position.get()).collect();
        distinct.sort_unstable();
        distinct.dedup();
        let array = format!(
            "{{{}}}",
            distinct
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",")
        );
        let statement = SqlStatement::with_params(
            format!(
                "DELETE FROM {} WHERE position = ANY($1::bigint[])",
                self.config.qualified_event()
            ),
            vec![serde_json::Value::String(array)],
        );

        let transport = HyperTransport::shared();
        let response = transport
            .round_trip(SqlRequest::single(statement))
            .await
            .unwrap_or_else(|error| {
                panic!(
                    "a broken test environment, not a non-conformant adapter: the removal \
                     could not reach {} ({error})",
                    transport.host()
                )
            });
        assert!(
            response.is_success(),
            "a broken test environment: the removal failed in schema `{}` (HTTP {}) — {}",
            self.schema(),
            response.status,
            String::from_utf8_lossy(&response.body)
                .chars()
                .take(400)
                .collect::<String>()
        );
        let removed = happenstance_neon::wire::ResponseBody::parse(&response.body)
            .unwrap_or_else(|error| {
                panic!("the removal answered a body that does not parse ({error})")
            })
            .result_sets()
            .first()
            .and_then(|result| result.row_count);
        assert_eq!(
            removed.and_then(|count| usize::try_from(count).ok()),
            Some(distinct.len()),
            "the rule names only positions this store holds, so the DELETE removes \
             one row for each of {distinct:?} in schema `{}`",
            self.schema()
        );
        Removed::Deleted
    }

    /// Supported: this store's writers overlap, which is where #570 was, and
    /// an append is one request to a server, so no schedule of polls can stop
    /// one.
    const STOPPED_WRITER: Capability = Capability::SUPPORTED;

    /// `happenstance-postgres`'s trigger, schema qualified. It is one for the
    /// statement and not for each row, because by the time a row's trigger runs
    /// the row's defaults may have given the transaction the id whose absence
    /// was #570. So it cannot see an event's type: it stops whichever writer
    /// comes first and lets the rest by.
    ///
    /// It waits by looking at a table, because one-shot HTTP can hold no lock
    /// for it to wait on, takes an advisory lock to say it is there, and gives
    /// up on its own after twenty seconds.
    async fn arm_stopped_writer(&self, _event_type: &happenstance_core::EventType) -> Armed {
        self.migrate().await;
        let schema = happenstance_neon::config::quote_ident(self.schema());
        let event = self.config.qualified_event();
        let statements = vec![
            SqlStatement::new(format!(
                "CREATE TABLE {schema}.writer_gate (released boolean NOT NULL)"
            )),
            SqlStatement::new(format!("INSERT INTO {schema}.writer_gate VALUES (false)")),
            SqlStatement::new(format!(
                "CREATE FUNCTION {schema}.stop_a_writer() RETURNS trigger LANGUAGE plpgsql AS \
                 $stop$ BEGIN \
                 IF NOT pg_try_advisory_xact_lock(589, hashtext(TG_TABLE_SCHEMA)) THEN \
                 RETURN NULL; END IF; \
                 FOR looked IN 1..2000 LOOP \
                 IF (SELECT released FROM {schema}.writer_gate) THEN RETURN NULL; END IF; \
                 PERFORM pg_sleep(0.01); \
                 END LOOP; \
                 RAISE EXCEPTION 'the fixture never released the writer it stopped'; \
                 END $stop$"
            )),
            SqlStatement::new(format!(
                "CREATE TRIGGER stop_a_writer BEFORE INSERT ON {event} FOR EACH STATEMENT \
                 EXECUTE FUNCTION {schema}.stop_a_writer()"
            )),
        ];
        execute(
            SqlRequest::batch(statements, happenstance_neon::IsolationLevel::ReadCommitted),
            "the stopped writer's trigger",
            self.schema(),
        )
        .await;
        Armed::Staged
    }

    /// Asks the endpoint until a transaction holds the trigger's lock.
    ///
    /// # Panics
    ///
    /// When none does within [`SETTLE_DEADLINE`], or the endpoint cannot
    /// answer.
    async fn until_a_writer_stops(&self) {
        // The column is named for `settle_probe`, which reads that one.
        let probe = format!(
            "SELECT (EXISTS (SELECT 1 FROM pg_locks WHERE locktype = 'advisory' \
             AND classid = 589 AND objsubid = 2 \
             AND objid::bigint = hashtext('{}')::bigint & 4294967295))::text AS visible",
            self.schema().replace('\'', "''"),
        );
        let stopped = async {
            while !settle_probe(&probe).await {
                tokio::time::sleep(SETTLE_FIRST_PAUSE).await;
            }
        };
        tokio::time::timeout(SETTLE_DEADLINE, stopped)
            .await
            .unwrap_or_else(|_elapsed| {
                panic!(
                    "a broken test environment: no writer reached the trigger in schema `{}` \
                     within {SETTLE_DEADLINE:?}",
                    self.schema()
                )
            });
    }

    async fn release_stopped_writer(&self) {
        let schema = happenstance_neon::config::quote_ident(self.schema());
        execute(
            SqlRequest::single(SqlStatement::new(format!(
                "UPDATE {schema}.writer_gate SET released = true"
            ))),
            "the stopped writer's release",
            self.schema(),
        )
        .await;
    }
}

// -------------------------------------------------------------------------
// The projection fixture
// -------------------------------------------------------------------------

/// A live projection store over one isolated schema.
///
/// Beside [`NeonFixture`] rather than in `tests/neon_projection.rs`, because both
/// need the same sweep, the same schema-per-instance isolation and the same
/// transport — and a second copy of that is how the two would later disagree.
/// What differs is the migration each applies.
///
/// One instance is one backing store, which is the premise
/// `commit_rejects_a_foreign_batch` rests on: it opens the fixture **twice** and
/// expects the two to be strangers.
#[cfg(all(feature = "projection-store", feature = "conformance"))]
#[derive(Debug)]
pub(crate) struct NeonProjectionFixture {
    config: NeonConfig,
    migrated: OnceCell<()>,
}

#[cfg(all(feature = "projection-store", feature = "conformance"))]
impl NeonProjectionFixture {
    /// Mints a fresh, empty schema name for this instance.
    ///
    /// The prefix is `hsp_` rather than `hs_` so that the two fixtures cannot
    /// collide. They mint from separate counters, so one prefix would name two
    /// different schemas in one process — and the symptom would be one fixture's
    /// rows appearing in the other's isolation rule.
    pub(crate) fn new() -> Self {
        Self {
            config: NeonConfig::default().with_schema(mint_schema("hsp")),
            migrated: OnceCell::const_new(),
        }
    }

    /// The schema this instance owns.
    pub(crate) fn schema(&self) -> &str {
        &self.config.schema
    }

    /// This instance's configuration.
    pub(crate) fn config(&self) -> &NeonConfig {
        &self.config
    }

    /// Migration 2 **and** the probe table, in that order.
    ///
    /// The probe table is the suite's own read model and is deliberately not a
    /// file in `migrations/`, so the fixture is the thing that has to create it —
    /// which is also the check that `projection_store::probe_table` stays
    /// applicable SQL rather than drifting into prose.
    async fn migrate(&self) {
        self.migrated
            .get_or_init(|| async {
                sweep_once().await;
                let mut statements: Vec<SqlStatement> =
                    migration::render(migration::MIGRATION_2, &self.config)
                        .into_iter()
                        .map(SqlStatement::new)
                        .collect();
                statements.push(SqlStatement::new(
                    happenstance_neon::projection_store::probe_table(&self.config),
                ));
                execute(
                    SqlRequest::batch(statements, happenstance_neon::IsolationLevel::ReadCommitted),
                    "migration 2 and the probe table",
                    self.schema(),
                )
                .await;
            })
            .await;
    }
}

#[cfg(all(feature = "projection-store", feature = "conformance"))]
impl happenstance_testkit::ProjectionFixture for NeonProjectionFixture {
    type Store = happenstance_neon::NeonProjectionStore<HyperTransport>;

    /// A MUST, and this adapter meets it for real. A second `connect` is a second
    /// store over the same schema with its **own** stamp, so the two are
    /// strangers to each other's batches and neighbours in the same tables —
    /// which is the pair of properties the rules need. It is not a refcount
    /// clone: `NeonProjectionStore::new` mints a fresh identity.
    const SECOND_HANDLE: Capability = Capability::SUPPORTED;

    /// Declined, by scope: `NeonProjectionStore` offers **no way to mark a
    /// projection protected**.
    ///
    /// PS-18 makes refusal a mechanism the port supplies and leaves *what to
    /// protect* to the domain. This adapter has no call a caller could make to
    /// name a protected projection, so `reset` returns `ResetError::Refused` on
    /// no path at all and a fixture claiming the capability would fail
    /// `refused_reset_changes_nothing` at its first assertion. The mechanism is
    /// not what is wrong: `happenstance-sqlite` supports the capability through
    /// a `projection_protection` table its caller writes (#118), and the same
    /// table here is additive public API that waits on its own issue (#406).
    ///
    /// The reason is written here in this store's own words rather than inherited
    /// from the testkit's default, which is what CF-18 asks for — and it is this
    /// store's, not `happenstance-postgres`'s: the argument happens to land the
    /// same way, and a declension copied because it landed the same way is the
    /// declension-by-inheritance CF-18 forbids.
    const RESET_REFUSAL: Capability = Capability::declined(
        "NeonProjectionStore has no call that marks a projection protected, so \
         there is no projection it could decline to reset and `reset` returns \
         `Refused` on no path at all. This is a gap in scope, not a judgement on the \
         mechanism: happenstance-sqlite refuses through a `projection_protection` \
         table the caller writes with `protect_from_reset`, and the same table over \
         Neon's one-shot HTTP is tracked as #406",
    );

    /// Supported, and armed for real: a `BEFORE INSERT OR UPDATE` trigger on the
    /// checkpoint table raising an exception aborts the **checkpoint** half of a
    /// commit whose read-model half is already in the same batch.
    ///
    /// It is the only way PS-1's second conjunct is observable at all — nothing a
    /// caller holds can make a conformant `commit` fail — and the whole batch is
    /// one server-side transaction, so the abort takes the read-model statements
    /// with it. That is exactly what the rule then reads back and finds unchanged.
    const COMMIT_FAULT: Capability = Capability::SUPPORTED;

    /// Supported, for [`NeonFixture`]'s `REOPEN` reason: the schema lives on the
    /// server and outlives every handle, and this adapter holds no connection,
    /// no session and no cache on the client — every request authenticates and
    /// routes on its own. So the mechanism CF-17 asks the fixture to state is
    /// that there is nothing on the client a new handle would not discard by
    /// construction; what `reopen` must not do is drop and recreate the schema.
    const REOPEN: Capability = Capability::SUPPORTED;

    async fn connect(&self) -> Self::Store {
        self.migrate().await;
        happenstance_neon::NeonProjectionStore::new(HyperTransport::shared(), self.config.clone())
    }

    async fn reopen(&self) -> Reopened {
        // Nothing to discard, and that is the honest implementation rather than
        // a convenient one: a `NeonProjectionStore` carries a transport handle,
        // a configuration and a stamp, and the rule has dropped every one it
        // held. The next `connect` mints a new store over the same schema.
        Reopened::Discarded
    }

    async fn arm_commit_fault(&self) {
        self.migrate().await;
        let schema = happenstance_neon::config::quote_ident(self.schema());
        let checkpoint = self.config.qualified_checkpoint();
        let statements = vec![
            SqlStatement::new(format!(
                "CREATE OR REPLACE FUNCTION {schema}.projection_commit_fault() RETURNS trigger AS \
                 $fault$ BEGIN RAISE EXCEPTION 'the fixture armed a commit fault'; END $fault$ \
                 LANGUAGE plpgsql"
            )),
            SqlStatement::new(format!(
                "DROP TRIGGER IF EXISTS projection_commit_fault_trigger ON {checkpoint}"
            )),
            // `BEFORE INSERT OR UPDATE` covers both arms because the checkpoint
            // write is an upsert, so which one Postgres reaches depends on
            // whether the projection has committed before.
            SqlStatement::new(format!(
                "CREATE TRIGGER projection_commit_fault_trigger \
                 BEFORE INSERT OR UPDATE ON {checkpoint} \
                 FOR EACH ROW EXECUTE FUNCTION {schema}.projection_commit_fault()"
            )),
        ];
        execute(
            SqlRequest::batch(statements, happenstance_neon::IsolationLevel::ReadCommitted),
            "the commit fault",
            self.schema(),
        )
        .await;
    }
}

// -------------------------------------------------------------------------
// Shared machinery
// -------------------------------------------------------------------------

// `mint_schema`, `sweep_once` and `arm_mid_batch_fault`'s trigger are restated for the ingest
// tests, in `src/event_store/ingest/tests/endpoint.rs` and `family.rs`: change both.

/// A schema name carrying the second it was minted in, the process and an
/// ordinal.
///
/// The timestamp is what makes [`sweep_once`] safe; the process id is what stops
/// two binaries colliding; the ordinal is what stops two instances in one process
/// colliding.
fn mint_schema(prefix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let ordinal = NEXT.fetch_add(1, Ordering::Relaxed);
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{prefix}_{seconds}_{}_{ordinal}", std::process::id())
}

/// Drops every fixture-shaped schema older than [`SWEEP_AFTER_SECONDS`], once per process.
///
/// A Neon branch persists, so without this the event-store family's ninety-odd
/// schemas per run accumulate forever. Keyed on age rather than on "not mine"
/// because two test binaries run concurrently under one `cargo test`.
async fn sweep_once() {
    SWEPT
        .get_or_init(|| async {
            let transport = HyperTransport::shared();
            let listing = SqlRequest::single(SqlStatement::new(
                "SELECT nspname FROM pg_namespace \
                 WHERE nspname ~ '^hsp?_[0-9]+_[0-9]+_[0-9]+$'",
            ))
            .read_only();
            let Ok(response) = transport.round_trip(listing).await else {
                // A sweep that cannot run is housekeeping that did not happen,
                // never a reason to fail a rule. The migration below will report
                // a genuinely unreachable endpoint with a message that names it.
                return;
            };
            let Ok(body) = happenstance_neon::wire::ResponseBody::parse(&response.body) else {
                return;
            };
            let cutoff = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                .saturating_sub(SWEEP_AFTER_SECONDS);

            let stale: Vec<SqlStatement> = body
                .result_sets()
                .first()
                .map(|result| result.rows.as_slice())
                .unwrap_or_default()
                .iter()
                .filter_map(|row| row.get("nspname")?.as_str())
                .filter(|name| minted_at(name).is_some_and(|seconds| seconds < cutoff))
                .map(|name| {
                    SqlStatement::new(format!(
                        "DROP SCHEMA {} CASCADE",
                        happenstance_neon::config::quote_ident(name)
                    ))
                })
                .collect();

            if stale.is_empty() {
                return;
            }
            let _ = transport
                .round_trip(SqlRequest::batch(
                    stale,
                    happenstance_neon::IsolationLevel::ReadCommitted,
                ))
                .await;
        })
        .await;
}

/// The second a fixture schema was minted in, out of its own name.
fn minted_at(schema: &str) -> Option<u64> {
    schema.split('_').nth(1)?.parse().ok()
}

/// Sends `request` and panics with an environment message if it did not succeed.
///
/// # Panics
///
/// On any failure to reach or prepare the endpoint. That is deliberate and it is
/// the trait's own rule: a fixture that cannot connect is a broken **test
/// environment**, not a non-conformant adapter, and [`Fixture::connect`] has no
/// `Result` so that "the endpoint is down" and "the adapter is wrong" cannot
/// arrive through one channel. The connection string is never part of the message.
async fn execute(request: SqlRequest, what: &str, schema: &str) {
    let transport = HyperTransport::shared();
    let host = transport.host().to_owned();
    let response = transport.round_trip(request).await.unwrap_or_else(|error| {
        panic!(
            "a broken test environment, not a non-conformant adapter: {what} could not \
             reach {host} ({error})"
        )
    });
    assert!(
        response.is_success(),
        "a broken test environment: {what} failed in schema `{schema}` at {host} \
         (HTTP {}) — {}",
        response.status,
        String::from_utf8_lossy(&response.body)
            .chars()
            .take(400)
            .collect::<String>()
    );
}

/// How long [`NeonFixture`]'s settle waits before it fails the rule.
///
/// `happenstance-postgres`'s deadline, for its reason: seven times the longest
/// lag measured behind a five-second write elsewhere on the server.
const SETTLE_DEADLINE: Duration = Duration::from_secs(30);

/// The first pause between two settle probes. Each pause doubles.
const SETTLE_FIRST_PAUSE: Duration = Duration::from_millis(1);

/// The longest pause between two settle probes.
const SETTLE_PAUSE_CEILING: Duration = Duration::from_millis(100);

/// One settle probe: whether the endpoint answered `probe` with `true`.
///
/// # Panics
///
/// When the endpoint cannot be reached, refuses the probe, or answers with a
/// body that does not parse. The message names the probe, as [`execute`]'s does.
async fn settle_probe(probe: &str) -> bool {
    let transport = HyperTransport::shared();
    let response = transport
        .round_trip(SqlRequest::single(SqlStatement::new(probe)).read_only())
        .await
        .unwrap_or_else(|error| {
            panic!(
                "a broken test environment, not a non-conformant adapter: `{probe}` could \
                 not reach {} ({error})",
                transport.host()
            )
        });
    assert!(
        response.is_success(),
        "a broken test environment: `{probe}` failed (HTTP {}) — {}",
        response.status,
        String::from_utf8_lossy(&response.body)
            .chars()
            .take(400)
            .collect::<String>()
    );
    let body = happenstance_neon::wire::ResponseBody::parse(&response.body)
        .unwrap_or_else(|error| panic!("`{probe}` answered a body that does not parse ({error})"));
    body.result_sets()
        .first()
        .and_then(|result| result.text(0, "visible"))
        == Some("true")
}
