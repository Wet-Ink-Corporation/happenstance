//! The live-Postgres fixture, and the container it talks to.
//!
//! # Why this is `support/mod.rs` and not `support.rs`
//!
//! Cargo compiles every file directly under `tests/` as its own test binary. A
//! `tests/support.rs` would therefore be built, linked and run as a target of
//! its own — one that contains no `#[test]` and so reports success having
//! executed nothing. `happenstance-sqlite` has a test asserting this out of the
//! filesystem for the same reason.
//!
//! # Three things are won or lost in this file and no conformance rule can see
//! any of them
//!
//! 1. **`connect()` must hand out a genuine second handle.** It returns a
//!    `PgPool` clone, which is an `Arc` internally and shares the connection
//!    pool — so two handles are two pooled connections onto one schema. Handing
//!    back a clone of one `PostgresEventStore` would pass
//!    `two_handles_observe_each_others_appends` perfectly while filling none of
//!    the handle-multiplicity axis.
//! 2. **`new()` must mint a genuinely isolated backing store.** It creates a
//!    schema per instance. Pointing every instance at `public` is exactly what
//!    `two_fixture_instances_observe_none_of_each_others_appends` exists to
//!    catch, and `MemoryFixture::sharing` is the in-tree implementation that
//!    deliberately fails it.
//! 3. **The ceilings must be stated.** Leaving them `None` produces a *green*
//!    suite in which `append_reports_exceeded_store_limits` reports a skip that
//!    is indistinguishable from a pass to anyone reading an exit code.
//!
//! # Why one container and a schema per instance
//!
//! The conformance suite constructs a fixture instance per rule — around ninety
//! of them for the event-store family alone. A container per instance would be
//! correct and would turn the live job into a timeout, so the container is
//! started **once** per test binary and each instance gets `CREATE SCHEMA`, a
//! pool whose `search_path` points at it, and migration 1 applied inside it.
//!
//! That interacts with the migration mechanism, and the interaction is why
//! `sqlx`'s `migrate` feature stayed off: `_sqlx_migrations` is per-schema, so a
//! migrator would write one row of bookkeeping per instance about a history that
//! is one migration long. The manifest records the decision.
//!
//! # Why `connect` panics
//!
//! Because [`Fixture::connect`] has no `Result`, and the trait's own docs say
//! why: a fixture that cannot connect is a broken **test environment**, not a
//! non-conformant adapter, and a `Result` would put "the database is down" into
//! the same channel as "the adapter is wrong". This is the first fixture in the
//! workspace where those two are genuinely different events, so every panic
//! below names the container and the schema rather than letting a bare
//! "connection refused" reach a CI log.

#![allow(dead_code)]

use std::env::VarError;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use happenstance_postgres::event_store::PostgresEventStore;
#[cfg(all(feature = "projection-store", feature = "conformance"))]
use happenstance_postgres::live_projection_store::LivePostgresProjectionStore;
use happenstance_postgres::migration;
use happenstance_postgres::projection_store::PostgresProjectionStore;
use happenstance_postgres::sqlx::postgres::PgPoolOptions;
use happenstance_postgres::sqlx::{Executor, PgPool};
#[cfg(all(feature = "projection-store", feature = "conformance"))]
use happenstance_testkit::Reopened;
use happenstance_testkit::concurrency::CONTENDERS;
use happenstance_testkit::{Armed, Capability, Fixture, Removed, Settled};
use testcontainers::ReuseDirective;
use testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, GenericImage, ImageExt};
use tokio::sync::OnceCell;

/// A server to use instead of the container, as a connection URL.
const URL_VARIABLE: &str = "HAPPENSTANCE_POSTGRES_URL";

/// The image behind the server every fixture instance in this process shares.
///
/// Pinned to a **specific minor**, never a floating tag: an unpinned image makes
/// a red job unattributable to a change in this repository. `17.10` is the exact
/// server `experiments/position-visibility/` took its numbers on, so the adapter
/// and the measurement that chose its mechanism are checked against the same
/// build.
const POSTGRES_IMAGE: &str = "postgres";
const POSTGRES_TAG: &str = "17.10";
// Twinned in `src/event_store/ingest/tests/server.rs`, as are `CONTAINER_NAME` and
// `max_connections`: change both, or the ingest tests start a second server.

/// The port Postgres listens on inside the container. The host port is mapped
/// and is never this one — reading it back is what stops the suite colliding
/// with a developer's own server on 5432.
const POSTGRES_PORT: u16 = 5432;

/// The superuser the image creates, and the password we hand it.
///
/// Not a secret in any meaningful sense: it authenticates to a throwaway
/// container on a mapped ephemeral port that is destroyed with the test binary.
/// Written as constants rather than inline so the two places that need them
/// cannot drift.
/// The reused container's name. Fixed, so a second run finds the first's server
/// rather than starting another one.
const CONTAINER_NAME: &str = "happenstance-postgres-conformance";

const POSTGRES_USER: &str = "postgres";
const POSTGRES_PASSWORD: &str = "postgres";
const POSTGRES_DB: &str = "postgres";

/// The one server, found or started on first use.
///
/// `OnceCell` rather than `OnceLock` because starting it is async. A container's
/// handle is kept alive inside the cell, because dropping it stops the container.
static SERVER: OnceCell<Server> = OnceCell::const_new();

/// A running Postgres.
struct Server {
    /// Held, not used. `None` when [`URL_VARIABLE`] named the server.
    _container: Option<ContainerAsync<GenericImage>>,
    /// The connection URL for the default database.
    url: String,
    /// What a failure message calls it: never the URL, which may hold a password.
    label: String,
}

/// The server [`URL_VARIABLE`] names, or else the shared container.
///
/// # Panics
///
/// If the variable is not Unicode, or if Docker is unreachable or the image
/// cannot be pulled or started. That is an environment failure and the message
/// says so, rather than failing a rule for a reason unrelated to the adapter.
async fn server() -> &'static Server {
    SERVER
        .get_or_init(|| async {
            match std::env::var(URL_VARIABLE) {
                Ok(url) => {
                    return Server {
                        _container: None,
                        url,
                        label: format!("the server {URL_VARIABLE} names"),
                    };
                }
                Err(VarError::NotPresent) => {}
                Err(VarError::NotUnicode(_)) => {
                    panic!("a broken test environment: {URL_VARIABLE} is not Unicode")
                }
            }
            let container = GenericImage::new(POSTGRES_IMAGE, POSTGRES_TAG)
                .with_exposed_port(POSTGRES_PORT.tcp())
                // The image logs this line on stderr once it is genuinely
                // accepting connections. Waiting on the port alone races: the
                // first `postgres` process binds, runs initdb, and restarts.
                .with_wait_for(WaitFor::message_on_stderr(
                    "database system is ready to accept connections",
                ))
                .with_env_var("POSTGRES_PASSWORD", POSTGRES_PASSWORD)
                .with_env_var("POSTGRES_USER", POSTGRES_USER)
                .with_env_var("POSTGRES_DB", POSTGRES_DB)
                // Reused across runs, under a fixed name, and this is a bug fix
                // rather than an optimisation.
                //
                // Rust does not drop statics at process exit, so nothing stopped
                // the container and every run left another Postgres behind.
                // Twenty-seven had accumulated before a machine ran out of memory
                // in the middle of a suite.
                //
                // The crate's `watchdog` feature is the intended fix and does
                // not build on Windows (`SIGQUIT` is Unix-only), which this
                // workspace treats as first-class. Reuse bounds the leak at one
                // container instead: the first run starts it, every later run
                // attaches to it. Safe because isolation here is per-SCHEMA and
                // schema names carry the process id, so a reused server holds
                // one schema per fixture instance per run and no two collide.
                .with_container_name(CONTAINER_NAME)
                .with_reuse(ReuseDirective::Always)
                // The experiment that chose this adapter's mechanism ran
                // with `max_connections=200` and nothing else off-default
                // (`experiments/position-visibility/README.md` section 1).
                // Matching it is not cosmetic: the event-store family builds
                // around ninety fixture instances, each with a pool of
                // `CONTENDERS + 4`, and the stock 100 is comfortably inside
                // what a run can ask for while pools are still draining.
                .with_cmd(["postgres", "-c", "max_connections=200"])
                .start()
                .await
                .unwrap_or_else(|error| {
                    panic!(
                        "a broken test environment, not a non-conformant adapter: could not \
                         start `{POSTGRES_IMAGE}:{POSTGRES_TAG}` ({error}). Is the Docker \
                         daemon running? Or set {URL_VARIABLE} to a server's URL."
                    )
                });

            let host = container
                .get_host()
                .await
                .expect("a broken test environment: the container has no reachable host");
            let port = container
                .get_host_port_ipv4(POSTGRES_PORT.tcp())
                .await
                .expect("a broken test environment: the container mapped no host port");

            Server {
                _container: Some(container),
                url: format!(
                    "postgres://{POSTGRES_USER}:{POSTGRES_PASSWORD}@{host}:{port}/{POSTGRES_DB}"
                ),
                label: format!("{host}:{port}"),
            }
        })
        .await
}

/// The server's URL, for a test that starts a program of its own against it.
pub(crate) async fn server_url() -> &'static str {
    &server().await.url
}

/// One isolated Postgres schema, and handles onto it.
///
/// One instance is one backing store, which is CLAUDE.md's fixture rule and
/// `two_fixture_instances_observe_none_of_each_others_appends`'s subject.
#[derive(Debug)]
pub(crate) struct PostgresFixture {
    /// The schema this instance owns. Unique per instance per process.
    schema: String,
    /// Whether `connect` hands out the naive arm rather than the shipped one.
    ///
    /// Always `false` except in the negative control, and the field exists at
    /// all only under that control's `happenstance_naive_arm` cfg.
    #[cfg(happenstance_naive_arm)]
    naive: bool,
    /// This instance's one pool, built on first use.
    ///
    /// **One pool per instance, not one per `connect()`**, and the first
    /// implementation got this wrong in a way worth recording: it built a fresh
    /// pool on every `connect()`, so `CONTENDERS` handles meant `CONTENDERS`
    /// pools of `CONTENDERS + 4` connections each — up to 96 sessions against a
    /// server whose default `max_connections` is 100. The symptom was not a
    /// clear refusal but `pool timed out while waiting for an open connection`
    /// after four minutes, which is EC-002's failure mode arriving from the
    /// opposite direction: not a pool too small for its handles, but too many
    /// pools for one server.
    ///
    /// Sharing one pool is also the *right* answer rather than merely the
    /// affordable one. A `PgPool` hands out a different pooled connection per
    /// statement, so two stores sharing a pool still execute on different
    /// backend sessions — which is exactly the per-session hazard
    /// `SECOND_HANDLE` exists to expose (a cached `max(position)`, a
    /// per-connection snapshot, an advisory lock scoped to one pool member).
    pool: OnceCell<PgPool>,
    /// The open transaction that keeps later appends above the frontier, once
    /// [`arm_held_above_frontier`](Fixture::arm_held_above_frontier) has begun
    /// it. Dropping the fixture ends it.
    hold: OnceCell<sqlx::Transaction<'static, sqlx::Postgres>>,
}

impl PostgresFixture {
    /// Mints a fresh, empty schema name for this instance.
    ///
    /// Nothing reaches the server here: `new()` is synchronous because the macro
    /// calls it in an expression position, and every fixture instance would
    /// otherwise pay a round trip whether or not its rule ever connects. The
    /// schema is created on the first [`connect`](Fixture::connect).
    ///
    /// The name carries the process id as well as an ordinal because two test
    /// binaries — `postgres_conformance` and any sibling — share one container
    /// only if they share a process, which they do not; but they *may* share a
    /// developer's manually started server, and a collision there would make one
    /// binary's rows visible to the other's isolation rule.
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let ordinal = NEXT.fetch_add(1, Ordering::Relaxed);
        Self {
            schema: format!("hs_{}_{ordinal}", std::process::id()),
            pool: OnceCell::new(),
            hold: OnceCell::new(),
            #[cfg(happenstance_naive_arm)]
            naive: false,
        }
    }

    /// A fixture whose handles have the visibility mechanism removed.
    ///
    /// Everything else is identical -- same container, same schema-per-instance
    /// isolation, same migration, same append path. Only `head` and `read` lose
    /// the frontier predicate, which is the single difference the control is
    /// measuring. See `PostgresEventStore::new_naive`.
    #[cfg(happenstance_naive_arm)]
    pub(crate) fn naive() -> Self {
        Self {
            naive: true,
            ..Self::new()
        }
    }

    /// This instance's pool, for a test that needs to drive raw SQL against the
    /// same schema its handles use.
    ///
    /// Exposed only to the in-crate test targets. The conformance rules never
    /// need it; the negative-control probe does, because it has to control
    /// transaction ordering that no port method exposes.
    pub(crate) async fn pool_for_test(&self) -> PgPool {
        self.pool().await
    }

    /// The schema this instance owns, for tests that need to address it directly.
    pub(crate) fn schema(&self) -> &str {
        &self.schema
    }

    /// A pool whose every connection resolves unqualified names in this
    /// instance's schema.
    ///
    /// # Panics
    ///
    /// On any failure to reach or prepare the server. See the module docs.
    async fn pool(&self) -> PgPool {
        self.pool.get_or_init(|| self.build_pool()).await.clone()
    }

    /// Builds this instance's pool and prepares its schema. Called once.
    async fn build_pool(&self) -> PgPool {
        let pool = open_pool(&self.schema).await;
        self.prepare(&pool).await;
        pool
    }

    /// Applies migration 1 inside this instance's schema.
    ///
    /// The schema itself is created by [`open_pool`]; what is left here is the
    /// one thing the two fixtures in this module do differently.
    ///
    /// Idempotent in both halves, because `connect()` may be called many times
    /// on one instance and the second call must not fail. EC-004's requirement
    /// is that this fails at fixture construction with a message naming the
    /// environment rather than part way through a conformance rule.
    async fn prepare(&self, pool: &PgPool) {
        migration::apply(pool).await.unwrap_or_else(|error| {
            panic!(
                "a broken test environment: migration 1 failed in schema `{}` ({error}). \
                 A conformance rule that fails because the table is missing is an \
                 environment failure wearing an adapter defect's clothes.",
                self.schema
            )
        });
    }
}

/// Opens a pool whose every connection resolves unqualified names in `schema`,
/// creating the schema first.
///
/// Free rather than a method, because two fixtures in this module need the same
/// pool and the same isolation and differ only in **which migration** they then
/// apply. Extracting it is what stops the second fixture from being a copy of
/// the first with two lines changed — and a copy is how one of them would later
/// acquire a pool size the other does not have.
///
/// # Panics
///
/// On any failure to reach or prepare the server. See the module docs: an
/// environment failure must say so rather than surface as a conformance rule
/// failing for a reason that has nothing to do with the adapter.
async fn open_pool(schema_name: &str) -> PgPool {
    let server = server().await;
    let schema = schema_name.to_owned();

    // Sized from `CONTENDERS` rather than from the literal 8. The concurrency
    // family starts that many contenders, and a pool smaller than the number
    // of simultaneous handles **deadlocks rather than failing** — CF-33 says
    // there is no watchdog to tell the two apart, and the symptom is a CI
    // timeout, which is the least diagnosable failure this fixture could
    // ship. The headroom covers `SECOND_HANDLE`'s extra handle and any
    // bookkeeping connection a rule opens beside its contenders.
    let size = u32::try_from(CONTENDERS).expect("CONTENDERS fits in a u32") + 4;

    let pool = PgPoolOptions::new()
        .max_connections(size)
        // Nothing is held open just in case. Around ninety fixture
        // instances are constructed over one run of the event-store family,
        // and a pool that keeps a floor of idle connections turns that into
        // a server-side connection leak that only shows up near the end.
        .min_connections(0)
        .idle_timeout(Duration::from_secs(5))
        // Finite and short. The default is thirty seconds, which turns the
        // undersized-pool failure into four minutes of nothing and reads as
        // a hang — the least diagnosable failure this fixture could ship
        // (CF-33: there is no watchdog). Five seconds is far longer than a
        // healthy checkout on loopback and short enough that the message
        // below arrives while anyone is still watching.
        .acquire_timeout(Duration::from_secs(5))
        // Every connection in this pool, including ones created later to
        // meet demand, must land in this instance's schema — so the
        // `search_path` is set per connection rather than once after
        // construction. A pool that sets it on the first connection only is
        // a pool whose isolation quietly depends on how many rules ran.
        .after_connect(move |connection, _meta| {
            let schema = schema.clone();
            Box::pin(async move {
                connection
                    .execute(format!(r#"SET search_path TO "{schema}""#).as_str())
                    .await?;
                Ok(())
            })
        })
        .connect(&server.url)
        .await
        .unwrap_or_else(|error| {
            panic!(
                "a broken test environment, not a non-conformant adapter: could not open \
                     a pool onto schema `{}` at {} ({error})",
                schema_name, server.label,
            )
        });

    // `CREATE SCHEMA` is not run through the pool's own `after_connect` path —
    // that sets a `search_path` pointing at a schema that does not exist yet,
    // which Postgres tolerates — so the statement below names the schema
    // explicitly rather than relying on it.
    pool.execute(format!(r#"CREATE SCHEMA IF NOT EXISTS "{schema_name}""#).as_str())
        .await
        .unwrap_or_else(|error| {
            panic!("a broken test environment: could not create schema `{schema_name}` ({error})")
        });

    pool
}

impl Fixture for PostgresFixture {
    type Store = PostgresEventStore;

    /// Postgres answers this with a second pooled connection onto the same
    /// schema. It is the only MUST among the capabilities, and declining it
    /// makes `two_handles_observe_each_others_appends` **panic** quoting the
    /// fixture's own words rather than skip.
    const SECOND_HANDLE: Capability = Capability::SUPPORTED;

    /// Supported, and answered on the merits rather than conveniently.
    ///
    /// The schema outlives every pool opened onto it — it is dropped when the
    /// container stops, which is when the process ends — so closing all handles
    /// and opening a new one observes exactly what was committed. That is
    /// precisely what `REOPEN` means here: it is the weaker of the two things
    /// "restart" could mean, and the trait says so.
    const REOPEN: Capability = Capability::SUPPORTED;

    /// **Declined**, and this is the one capability this adapter exists to be
    /// unable to offer.
    ///
    /// The crate root says it in its own words: *"Read-your-own-writes does not
    /// hold, and is not claimed."* ES-10 is bought with a frontier: a row
    /// becomes visible once every transaction older than its `xmin` has ended,
    /// and those are the **server's** transactions, not this store's. An
    /// unrelated open transaction in an unrelated database holds it
    /// back, measured at 0.688 ms unloaded and 4010.719 ms behind a five-second
    /// write elsewhere.
    ///
    /// Measured consequence, which is why this override exists: the model
    /// family passes on a quiet machine and fails on a loaded one, on the
    /// **same** deterministic op sequence. All 256 cases pass against a local
    /// container; the same commit fails on a CI runner at op 0 of case 1 with
    /// *"the log holds 0 event(s); 3 were accepted"*. That is a flake, and
    /// `[FROZEN]` CF-33 names a flaky conformance rule as worse than none.
    ///
    /// Declining does not skip the rule. The family holds this store to its
    /// trailing model, under which that same read is lag rather than a
    /// failure: a prefix of what was accepted, never shrinking, with every
    /// condition verdict judged over what the store holds. So the rule runs
    /// against this fixture, and the CI job checks that it did.
    ///
    /// Nor does it skip the named rules that read back their own writes. Each
    /// asks [`settle_frontier`](Fixture::settle_frontier) first (CF-42), and
    /// this fixture waits there for the frontier, so the rule runs and the CI
    /// job checks that none reported a skip under this capability.
    const READ_YOUR_OWN_WRITES: Capability = Capability::declined(
        "reads and `head` stop at the highest row whose `xmin` is below \
         `pg_snapshot_xmin(pg_current_snapshot())`, so an append this caller \
         was just told succeeded is not visible to it until every transaction \
         open anywhere on the server when it committed has ended. `append` \
         returning `Ok(P)` is a durability promise, not a visibility one.",
    );

    /// Supported, and armed for real.
    ///
    /// It was declined while `append` was `todo!()` — a fault armed against a
    /// body that did not exist would have made
    /// `append_is_atomic_under_a_mid_batch_fault` report on nothing. `append`
    /// exists now, and taking the trait's silent default on a store that can
    /// genuinely co-operate is the one outcome the architecture brief singles
    /// out as wrong.
    ///
    /// The injection is an `AFTER INSERT` trigger that counts rows within the
    /// statement and raises on the `after + 1`-th. It works precisely because
    /// this adapter inserts a batch as **one** multi-row statement: the raise
    /// aborts that statement, which aborts the transaction, which is the atomic
    /// unit `append` promises.
    const MID_BATCH_FAULT: Capability = Capability::SUPPORTED;

    /// **Supported, and armed for real.** This fixture is the one that owed it.
    ///
    /// The capability's default declension says the injection "has to come from
    /// the adapter and this one has none to offer", and that was false here:
    /// `PgReadStream` asks the server for one page after another, and any of
    /// those statements can fail part-way, so it is exactly the
    /// paged adapter the capability was invented for. `happenstance-sqlite`
    /// declines saying *"the paged adapters are where this capability has
    /// something to inject"*; this is a paged adapter, and CF-18's
    /// declension-by-inheritance check is what surfaced the gap.
    ///
    /// See [`PostgresFixture::arm_read_fault`] for what is injected and why the
    /// two obvious injections are not.
    const READ_FAULT: Capability = Capability::SUPPORTED;

    /// **Supported, and staged for real.** This adapter is one of the two the
    /// capability exists for: a row is visible once no running transaction is
    /// older than its `xmin`, so a committed row can be held and not yet read. ES-41 reads the probe as *held* (ADR-0095), and
    /// `contains_event_id_reports_a_held_row_above_the_frontier` is the rule
    /// that checks this store answers that way.
    ///
    /// See [`PostgresFixture::arm_held_above_frontier`] for how the row is
    /// staged, and what holding the frontier back asks of the test run.
    const HELD_ABOVE_FRONTIER: Capability = Capability::SUPPORTED;

    /// Mirrored from the adapter's own constants, never restated as literals.
    ///
    /// A number restated here is a number that drifts from the one `append`
    /// enforces, and the rule checks the fixture's copy — so the drift would
    /// show up as a conformance failure blaming the adapter.
    const MAX_EVENT_DATA_LEN: Option<usize> = Some(PostgresEventStore::MAX_EVENT_DATA_LEN);
    const MAX_TAGS_PER_EVENT: Option<usize> = Some(PostgresEventStore::MAX_TAGS_PER_EVENT);
    const MAX_EVENTS_PER_BATCH: Option<usize> = Some(PostgresEventStore::MAX_EVENTS_PER_BATCH);

    async fn connect(&self) -> Self::Store {
        // `prepare` runs inside the pool's one-time initialisation rather
        // than here: it is idempotent, but running it per `connect()` spends
        // two round trips on every handle to re-establish a schema that
        // cannot have gone away.
        let pool = self.pool().await;
        #[cfg(happenstance_naive_arm)]
        if self.naive {
            return PostgresEventStore::new_naive(pool);
        }
        PostgresEventStore::new(pool)
    }

    async fn arm_mid_batch_fault(&self, after: usize) {
        let pool = self.pool().await;
        let threshold = i64::try_from(after).unwrap_or(i64::MAX) + 1;
        // A per-statement counter, reset by the trigger's own creation, so the
        // fault fires once for the next batch rather than for every batch.
        let sql = format!(
            r"
            CREATE OR REPLACE FUNCTION mid_batch_fault() RETURNS trigger AS $fn$
            DECLARE seen bigint;
            BEGIN
                seen := coalesce(nullif(current_setting('hs.fault_seen', true), ''), '0')::bigint + 1;
                PERFORM set_config('hs.fault_seen', seen::text, false);
                IF seen = {threshold} THEN
                    RAISE EXCEPTION 'the fixture armed a mid-batch fault';
                END IF;
                RETURN NEW;
            END $fn$ LANGUAGE plpgsql;

            CREATE TRIGGER mid_batch_fault_trigger
                AFTER INSERT ON event
                FOR EACH ROW EXECUTE FUNCTION mid_batch_fault();
            "
        );
        pool.execute(sql.as_str())
            .await
            .expect("a broken test environment: could not arm the mid-batch fault");
    }

    /// Arms the next `read` to fail while its page is being read.
    ///
    /// # What is injected
    ///
    /// The `event` relation is renamed aside and replaced by a view over it whose
    /// `WHERE` calls a `plpgsql` function that raises above a threshold. The
    /// reader's `SELECT … FROM event` then plans and starts normally, and the
    /// raise arrives **while the statement is reading rows** —
    /// which is the failure this capability is about. A `read` that failed at
    /// name resolution would be a different fault wearing the same name.
    ///
    /// The threshold is 2 and the rule appends 4, so the fault is genuinely
    /// part-way rather than at the first row. A page is 1,024 events, so all four
    /// rows are asked for in one statement; the raise is what that statement
    /// answers with instead of a page.
    ///
    /// # Why not the two injections this fixture's declension used to name
    ///
    /// It said `pg_terminate_backend` against the reader's own backend between
    /// two pages, or closing the cursor a read had then. Neither survives contact:
    ///
    /// * **Arming happens before the read starts.** The trait requires it —
    ///   *"a rule connects before it arms"* — so at this point there is no reader
    ///   backend in flight to terminate and no cursor to close. Both injections
    ///   presuppose a read already running, which is a fixture API this port does
    ///   not have and CF-39 says it should not acquire: `arm_read_fault` takes no
    ///   index precisely because a read's granularity belongs to the adapter.
    /// * **A pool absorbs the first one anyway.** Terminating an *idle* pooled
    ///   backend is invisible: `sqlx` tests a connection before handing it out and
    ///   opens a fresh one. That is CF-39's named hazard — *"a connection killed
    ///   mid-statement behind a reconnect-and-retry pool"* — arriving one step
    ///   earlier, and a fixture whose arming is silently absorbed passes this rule
    ///   vacuously, which is the outcome CF-39 forbids.
    /// * **There is no cursor to close.** A read has held none since `0.9.0`, and
    ///   while it did, no second connection could close another session's.
    ///
    /// The rename is reversible and destroys nothing: the rows stay in
    /// `event_read_fault_source`, and the view reads them. It fires for the life
    /// of this fixture instance, which is honest rather than convenient — the
    /// rule reads exactly once after arming, and every rule gets its own fixture,
    /// so "fires once" and "fires from now on" are the same run.
    ///
    /// # Panics
    ///
    /// On any failure to reach or prepare the server. See the module docs.
    async fn arm_read_fault(&self) {
        let pool = self.pool().await;
        pool.execute(READ_FAULT_INJECTION)
            .await
            .unwrap_or_else(|error| {
                panic!("a broken test environment, not a non-conformant adapter: {error}")
            });
    }

    /// Arms every later append to land above the visibility frontier.
    ///
    /// # What is staged
    ///
    /// A transaction that has taken its id and stays open, which is what holds
    /// the frontier back in a deployment. The append itself runs unchanged: same
    /// statement, same transaction, same commit. Its row is committed and held,
    /// and the read path's own predicate keeps it out of `read` and `head`,
    /// because the row's `xmin` is newer than the open transaction. The probe is
    /// then asked about a row its read path cannot see, which is the question
    /// ES-41's reading settles.
    ///
    /// # Why the frontier is held, and what that costs
    ///
    /// The frontier compares a row's `xmin` (#586), which the server stamps and
    /// nothing in a schema can set. Until then this fixture lifted the row
    /// instead, with a trigger on `xact_id`, and so touched its own schema only.
    /// The frontier is **server-wide**, so while the hold lasts every other
    /// schema on the server reads without its latest writes. These targets
    /// therefore run with `--test-threads=1`, as `postgres_conformance.rs` says
    /// and CI does. Two test binaries on one server would still disturb each
    /// other: the settle waits it out, and the deadline there names the cause.
    ///
    /// The hold lasts as long as this fixture instance, which is what the trait
    /// asks for, and arming twice holds it once.
    ///
    /// # Panics
    ///
    /// On any failure to reach or prepare the server. See the module docs.
    async fn arm_held_above_frontier(&self) -> Armed {
        self.hold
            .get_or_init(|| async {
                let held = async {
                    let mut holding = self.pool().await.begin().await?;
                    holding.execute("SELECT pg_current_xact_id()").await?;
                    Ok::<_, sqlx::Error>(holding)
                };
                held.await.unwrap_or_else(|error| {
                    panic!("a broken test environment, not a non-conformant adapter: {error}")
                })
            })
            .await;
        Armed::Staged
    }

    /// Waits until every row this instance's schema holds is below the
    /// visibility frontier, so the next `read` or `head` shows all of them.
    ///
    /// # What it waits for
    ///
    /// [`SETTLE_PROBE`]: no row in `event` above the highest one whose `xmin` is
    /// below `pg_snapshot_xmin(pg_current_snapshot())`, which is the read path's
    /// own predicate negated. The frontier of a log that is only appended to never
    /// moves backward, so a row below it for this probe is below it for every
    /// later read. Removing the highest row does lower it, to the row beneath,
    /// which hides nothing that is left. Only this schema's rows
    /// are asked about; a transaction open elsewhere on the server delays the
    /// answer and does not change it.
    ///
    /// The probe repeats with a doubling pause, from 1 ms to 100 ms. The waiting
    /// is here rather than in the rule because CF-33 forbids a rule to wait.
    ///
    /// # Settling after arming does not succeed
    ///
    /// After [`arm_held_above_frontier`](Fixture::arm_held_above_frontier) this
    /// instance itself holds the frontier below every later append, so a
    /// settle would reach the deadline below. After
    /// [`arm_read_fault`](Fixture::arm_read_fault) the probe reads the faulting
    /// view, whose `read_fault_guard` raises on any row it evaluates at a
    /// position above 2. So the probe errors at once rather than waiting out the
    /// deadline, and the settle panics naming it. No rule settles after either.
    ///
    /// # Panics
    ///
    /// When the frontier has not passed every row after [`SETTLE_DEADLINE`], or
    /// the server cannot answer the probe. The message names the probe.
    async fn settle_frontier(&self) -> Settled {
        let pool = self.pool().await;
        let settled = async {
            let mut pause = SETTLE_FIRST_PAUSE;
            loop {
                if frontier_passes_every_row(&pool).await {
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
                     {SETTLE_DEADLINE:?}: `{SETTLE_PROBE}` still answered false. A \
                     transaction open on the server holds the frontier back, or a \
                     rule settled after arming a held row.",
                    self.schema
                )
            })
    }

    async fn reopen(&self) {
        // Every handle this fixture handed out owns its own `PgPool`, and this
        // fixture keeps none of them — so there is nothing here to close, and
        // the rows are in the schema either way. What `reopen` must *not* do is
        // drop and recreate the schema: that would make
        // `acknowledged_writes_survive_a_reopen` pass by making it vacuous,
        // which is the trap `happenstance-sqlite`'s fixture documents at the
        // equivalent line.
        //
        // Postgres holds no process-level state on the client side that a new
        // pool would not discard by construction, so the honest implementation
        // of "discard handle state" is to do nothing and let the next
        // `connect()` open a genuinely new pool.
    }

    /// Supported: a raw `DELETE` on this instance's `event` table reaches the
    /// store's own storage, which is what a retention job does.
    ///
    /// # Same store, and the allocator survives it
    ///
    /// Positions come from `event_position_seq`, and a sequence never rewinds
    /// on `DELETE`, so a removed position is never handed out again.
    /// `store_meta` is not touched, so the `StoreId` survives too.
    ///
    /// Never `TRUNCATE … RESTART IDENTITY`: the sequence is `OWNED BY
    /// event.position`, so `RESTART IDENTITY` would rewind it. That, `setval`,
    /// a `pg_restore` and a Neon branch reset all rewind the allocator under
    /// the **same** `StoreId`, which is a different store (VT-6) and the open
    /// question `kb-open-question-postgres-neon-store-id-no-restore-001`
    /// records, not a removal.
    const REMOVAL: Capability = Capability::SUPPORTED;

    /// Deletes the named rows in one statement on this instance's pool, whose
    /// `search_path` is the instance's schema.
    ///
    /// One table, because tags are a `text[]` column on `event` rather than a
    /// table of their own. A rule that removes from a write group names the
    /// whole group, so the group's guard on its first row goes with it.
    ///
    /// # Panics
    ///
    /// On any failure to reach the server, and when the number of rows deleted
    /// is not the number of distinct positions named: the rule names only
    /// positions it appended, so either is a broken test environment.
    // The path is spelled out rather than imported, so that the lines above
    // keep the numbers the knowledge base cites.
    async fn remove_outside_port(
        &self,
        positions: &[happenstance_core::SequencePosition],
    ) -> Removed {
        let mut distinct: Vec<i64> = positions
            .iter()
            .map(|position| i64::try_from(position.get()).expect("a position fits bigint"))
            .collect();
        distinct.sort_unstable();
        distinct.dedup();

        let pool = self.pool().await;
        let removed = sqlx::query("DELETE FROM event WHERE position = ANY($1)")
            .bind(&distinct)
            .execute(&pool)
            .await
            .unwrap_or_else(|error| {
                panic!("a broken test environment, not a non-conformant adapter: {error}")
            })
            .rows_affected();
        assert_eq!(
            usize::try_from(removed).ok(),
            Some(distinct.len()),
            "the rule names only positions this store holds, so the DELETE \
             removes one row for each of {distinct:?} in schema `{}`",
            self.schema
        );
        Removed::Deleted
    }

    /// Supported: this store's writers overlap, which is where #570 was, and
    /// its `append` runs on a runtime, so no schedule of polls can stop one.
    const STOPPED_WRITER: Capability = Capability::SUPPORTED;

    /// Puts a trigger in front of the next `INSERT` into `event`, which waits
    /// for [`release_stopped_writer`](Fixture::release_stopped_writer).
    ///
    /// The adapter draws its positions in a statement before the `INSERT`, so a
    /// writer has them by then. The trigger is one for the statement, not one
    /// for each row, because a row's trigger runs too late to find #570: by
    /// then the row's defaults are filled in, and until #586 one of them gave
    /// the transaction the id whose absence was the defect. A statement's
    /// trigger cannot see an event's type, so it stops whichever writer comes
    /// first and lets the rest by.
    ///
    /// The trigger looks at a table and sleeps, rather than waiting for a lock
    /// held here, so a rule that panics leaves nothing locked. It takes an
    /// advisory lock to say it is there, because nothing else a stopped
    /// transaction writes can be seen. It gives up on its own after twenty
    /// seconds.
    async fn arm_stopped_writer(&self, _event_type: &happenstance_core::EventType) -> Armed {
        let sql = "CREATE TABLE writer_gate (released boolean NOT NULL); \
             INSERT INTO writer_gate VALUES (false); \
             CREATE FUNCTION stop_a_writer() RETURNS trigger LANGUAGE plpgsql AS $stop$ BEGIN \
             IF NOT pg_try_advisory_xact_lock(589, hashtext(TG_TABLE_SCHEMA)) THEN \
             RETURN NULL; END IF; \
             FOR looked IN 1..2000 LOOP \
             IF (SELECT released FROM writer_gate) THEN RETURN NULL; END IF; \
             PERFORM pg_sleep(0.01); \
             END LOOP; \
             RAISE EXCEPTION 'the fixture never released the writer it stopped'; \
             END $stop$; \
             CREATE TRIGGER stop_a_writer BEFORE INSERT ON event FOR EACH STATEMENT \
             EXECUTE FUNCTION stop_a_writer()";
        let pool = self.pool().await;
        pool.execute(sql).await.unwrap_or_else(|error| {
            panic!("a broken test environment, not a non-conformant adapter: {error}")
        });
        Armed::Staged
    }

    /// Asks the server until a transaction holds the trigger's lock.
    ///
    /// # Panics
    ///
    /// When none does within [`SETTLE_DEADLINE`], or the server cannot answer.
    async fn until_a_writer_stops(&self) {
        let pool = self.pool().await;
        let stopped = async {
            loop {
                let stands: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM pg_locks WHERE locktype = 'advisory' \
                     AND classid = 589 AND objsubid = 2 \
                     AND objid::bigint = hashtext(current_schema())::bigint & 4294967295)",
                )
                .fetch_one(&pool)
                .await
                .unwrap_or_else(|error| {
                    panic!("a broken test environment, not a non-conformant adapter: {error}")
                });
                if stands {
                    return;
                }
                tokio::time::sleep(SETTLE_FIRST_PAUSE).await;
            }
        };
        tokio::time::timeout(SETTLE_DEADLINE, stopped)
            .await
            .unwrap_or_else(|_elapsed| {
                panic!(
                    "a broken test environment: no writer reached the trigger in schema `{}` \
                     within {SETTLE_DEADLINE:?}",
                    self.schema
                )
            });
    }

    async fn release_stopped_writer(&self) {
        let pool = self.pool().await;
        pool.execute("UPDATE writer_gate SET released = true")
            .await
            .unwrap_or_else(|error| {
                panic!("a broken test environment, not a non-conformant adapter: {error}")
            });
    }
}

/// The read-fault injection, as SQL.
///
/// A constant so that the dollar-quoted `plpgsql` bodies sit on their own rather
/// than inside a method: they are the pieces of this file that are not Rust, and
/// burying them in an `unwrap_or_else` chain is how they stop being readable as
/// SQL.
///
/// Wrapped in a `DO` block guarded on `to_regclass`, so that arming twice on one
/// fixture instance is a no-op rather than an error: the rule arms once, and a
/// fixture whose arming is not idempotent fails on the second call for a reason
/// that has nothing to do with the adapter.
const READ_FAULT_INJECTION: &str = concat!(
    "CREATE OR REPLACE FUNCTION read_fault_guard(p bigint) RETURNS boolean AS ",
    "$guard$ BEGIN ",
    "IF p > 2 THEN RAISE EXCEPTION 'the fixture armed a read fault'; END IF; ",
    "RETURN true; ",
    "END; $guard$ LANGUAGE plpgsql;\n",
    "DO $arm$ BEGIN ",
    "IF to_regclass('event_read_fault_source') IS NULL THEN ",
    "ALTER TABLE event RENAME TO event_read_fault_source; ",
    // `xmin` by name: a view has no system columns, and the frontier reads it.
    "CREATE VIEW event AS SELECT *, xmin FROM event_read_fault_source ",
    "WHERE read_fault_guard(position); ",
    "END IF; ",
    "END $arm$;",
);

/// One [`SETTLE_PROBE`] against `pool`'s schema.
///
/// `true` on an empty table, so a caller that needs rows held above the
/// frontier must see `false` before it can say so.
///
/// # Panics
///
/// When the server cannot answer the probe. The message names it.
pub(crate) async fn frontier_passes_every_row(pool: &PgPool) -> bool {
    sqlx::query_scalar(SETTLE_PROBE)
        .fetch_one(pool)
        .await
        .unwrap_or_else(|error| {
            panic!(
                "a broken test environment, not a non-conformant adapter: \
                 `{SETTLE_PROBE}` failed ({error})"
            )
        })
}

/// Whether every row in this schema's `event` is below the visibility
/// frontier: the read path's predicate, negated and asked of the whole table.
///
/// Written out rather than taken from the adapter, which is what it checks.
/// Twinned, with the deadline below, in `src/event_store/ingest/tests/settle.rs`:
/// change both.
const SETTLE_PROBE: &str = "SELECT NOT EXISTS (SELECT 1 FROM event WHERE position > \
     coalesce((SELECT max(position) FROM event WHERE age(xmin) > \
     age(((pg_snapshot_xmin(pg_current_snapshot())::text::numeric % 4294967296)::text)::xid)), 0))";

/// How long [`PostgresFixture`]'s settle waits before it fails the rule.
///
/// Thirty seconds, which is seven times the longest lag measured behind a
/// five-second write elsewhere (4010.719 ms). A settle that reaches it is a
/// stuck server or a held row, and either should fail loudly rather than skip.
const SETTLE_DEADLINE: Duration = Duration::from_secs(30);

/// The first pause between two settle probes. Each pause doubles.
const SETTLE_FIRST_PAUSE: Duration = Duration::from_millis(1);

/// The longest pause between two settle probes.
const SETTLE_PAUSE_CEILING: Duration = Duration::from_millis(100);

// -------------------------------------------------------------------------
// The projection fixture
// -------------------------------------------------------------------------

/// One isolated Postgres schema, and projection-store handles onto it.
///
/// Beside [`PostgresFixture`] rather than in `tests/projection.rs`, because both
/// need the same container, the same schema-per-instance isolation and the same
/// pool sizing — and a second copy of that is how the two would later disagree
/// about `max_connections`. What differs is the migration each applies, which is
/// the one thing [`open_pool`] deliberately does not do.
///
/// One instance is one backing store, which is CLAUDE.md's fixture rule and the
/// premise `commit_rejects_a_foreign_batch` rests on: it opens the fixture
/// **twice** and expects the two to be strangers.
#[cfg(all(feature = "projection-store", feature = "conformance"))]
#[derive(Debug)]
pub(crate) struct PostgresProjectionFixture {
    /// The schema this instance owns. Unique per instance per process.
    schema: String,
    /// This instance's one pool, built on first use. See [`PostgresFixture`]'s
    /// field of the same name for why it is one pool and not one per `connect`.
    ///
    /// A `Mutex<Option<_>>` rather than that fixture's `OnceCell`, because this
    /// one is **replaced** on [`reopen`](happenstance_testkit::ProjectionFixture::reopen):
    /// a closed `PgPool` refuses every later acquire, so the reopen takes the
    /// pool out, closes it, and the next `connect` builds a new one. Tokio's
    /// mutex because the build awaits the server while holding the lock, which
    /// is what keeps two concurrent first `connect`s from building two pools.
    pool: tokio::sync::Mutex<Option<PgPool>>,
}

#[cfg(all(feature = "projection-store", feature = "conformance"))]
impl PostgresProjectionFixture {
    /// Mints a fresh, empty schema name for this instance.
    ///
    /// Nothing reaches the server here, for the reason [`PostgresFixture::new`]
    /// gives: the macro calls this in expression position.
    ///
    /// The prefix is `hsp_` rather than `hs_` so that the two fixtures cannot
    /// collide on a developer's manually started server. They mint from separate
    /// counters, so `hs_1234_1` would otherwise name two different schemas in one
    /// process — and the symptom would be one fixture's rows appearing in the
    /// other's isolation rule, which is the failure the process id is already
    /// there to prevent between binaries.
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let ordinal = NEXT.fetch_add(1, Ordering::Relaxed);
        Self {
            schema: format!("hsp_{}_{ordinal}", std::process::id()),
            pool: tokio::sync::Mutex::new(None),
        }
    }

    /// This instance's pool, for a test that needs to drive raw SQL against the
    /// same schema its handles use.
    pub(crate) async fn pool_for_test(&self) -> PgPool {
        self.pool().await
    }

    /// The schema this instance owns.
    pub(crate) fn schema(&self) -> &str {
        &self.schema
    }

    async fn pool(&self) -> PgPool {
        let mut slot = self.pool.lock().await;
        if let Some(pool) = slot.as_ref() {
            return pool.clone();
        }
        let pool = self.build_pool().await;
        *slot = Some(pool.clone());
        pool
    }

    /// Closes this instance's pool and forgets it, leaving the schema alone.
    ///
    /// `PgPool::close` waits for every checked-out connection to come back and
    /// closes them all, so afterwards no backend session holds anything this
    /// fixture handed out. The schema — the medium — is dropped only when the
    /// container stops, so the next `connect` builds a new pool onto exactly
    /// what was committed. What this must *not* do is drop and recreate the
    /// schema, which would make a reopen rule fail for the wrong reason.
    async fn close_pool(&self) {
        let taken = self.pool.lock().await.take();
        if let Some(pool) = taken {
            pool.close().await;
        }
    }

    /// Builds this instance's pool and applies the projection schema.
    ///
    /// Migration 2 **and** the probe table, in that order. The probe table is the
    /// suite's own read model and is deliberately not a file in `migrations/`, so
    /// the fixture is the thing that has to create it — which is also the check
    /// that `PROBE_TABLE` stays applicable SQL rather than drifting into prose.
    async fn build_pool(&self) -> PgPool {
        let pool = open_pool(&self.schema).await;

        migration::apply_projection(&pool)
            .await
            .unwrap_or_else(|error| {
                panic!(
                    "a broken test environment: migration 2 failed in schema `{}` ({error}). \
                     A conformance rule that fails because `projection_checkpoint` is \
                     missing is an environment failure wearing an adapter defect's clothes.",
                    self.schema
                )
            });

        pool.execute(happenstance_postgres::projection_store::PROBE_TABLE)
            .await
            .unwrap_or_else(|error| {
                panic!(
                    "a broken test environment: the probe table failed in schema `{}` ({error})",
                    self.schema
                )
            });

        pool
    }
}

#[cfg(all(feature = "projection-store", feature = "conformance"))]
impl happenstance_testkit::ProjectionFixture for PostgresProjectionFixture {
    type Store = PostgresProjectionStore;

    /// A MUST, and this adapter meets it for real. A second `connect` is a second
    /// store over the same pool, and a `PgPool` hands out a different pooled
    /// connection per statement — so two handles execute on **different backend
    /// sessions**, which is exactly the per-session hazard this capability exists
    /// to expose. It is not a refcount clone: the two stores carry distinct
    /// stamps, so they are strangers to each other's batches and neighbours in
    /// the same schema, which is the pair of properties the rules need.
    const SECOND_HANDLE: Capability = Capability::SUPPORTED;

    /// Declined, by scope: `PostgresProjectionStore` offers **no way to mark a
    /// projection protected**.
    ///
    /// PS-18 makes refusal a mechanism the port supplies and leaves *what to
    /// protect* to the domain. This adapter has no call a caller could make to
    /// name a protected projection, so `reset` returns `ResetError::Refused` on
    /// no path at all and a fixture claiming the capability would fail
    /// `refused_reset_changes_nothing` at its first assertion.
    ///
    /// The mechanism is not what is wrong. `happenstance-sqlite` supports this
    /// capability through a `projection_protection` table that the caller writes
    /// with `protect_from_reset` (#118), which keeps the choice with the domain.
    /// The same table here is additive public API on a published adapter, so it
    /// waits on its own issue (#406) rather than arriving in a fixture's reason.
    const RESET_REFUSAL: Capability = Capability::declined(
        "PostgresProjectionStore has no call that marks a projection protected, \
         so there is no projection it could decline to reset and `reset` returns \
         `Refused` on no path at all. This is a gap in scope, not a judgement on \
         the mechanism: happenstance-sqlite refuses through a \
         `projection_protection` table the caller writes with `protect_from_reset`, \
         and the same table here is tracked as #406",
    );

    /// Supported, and armed for real: a `BEFORE INSERT OR UPDATE` trigger on
    /// `projection_checkpoint` raising an exception aborts the **checkpoint** half
    /// of a commit whose read-model half has already run in the same transaction.
    ///
    /// That is the only way PS-1's second conjunct is observable at all — nothing
    /// a caller holds can make a conformant `commit` fail — and it is the same
    /// mechanism `PostgresFixture::arm_mid_batch_fault` uses one layer down.
    const COMMIT_FAULT: Capability = Capability::SUPPORTED;

    /// Supported, over a medium that outlives the process's hold on it: the
    /// schema lives on the server and is dropped only when the container stops.
    /// The mechanism CF-17 asks for is [`close_pool`](Self::close_pool) — the
    /// pool every handle shares is closed, so no backend session this fixture
    /// opened survives, and the next `connect` builds a new one onto the same
    /// schema.
    const REOPEN: Capability = Capability::SUPPORTED;

    /// One more store over this fixture's pool.
    ///
    /// A distinct instance rather than a clone, so it mints its own stamp: a
    /// clone is the same store and would accept the other's batches, which would
    /// make `commit_rejects_a_foreign_batch` pass for the wrong reason if the
    /// suite ever narrowed to one fixture instance.
    async fn connect(&self) -> Self::Store {
        PostgresProjectionStore::new(self.pool().await)
    }

    async fn reopen(&self) -> Reopened {
        self.close_pool().await;
        Reopened::Discarded
    }

    /// Arms a trigger that aborts the checkpoint half of the next commit.
    ///
    /// Two objects rather than one, which is the whole difference from SQLite's
    /// inline `RAISE(ABORT, …)`: Postgres has no inline trigger body, so this is a
    /// `plpgsql` function and then a trigger that calls it. Both are created in
    /// this instance's schema, because the pool's `search_path` points there.
    ///
    /// `CREATE OR REPLACE` for the function and `DROP … IF EXISTS` before the
    /// trigger, because Postgres has no `CREATE TRIGGER IF NOT EXISTS` and a
    /// fixture whose arming is not idempotent fails on its second call rather
    /// than arming twice.
    ///
    /// `BEFORE INSERT OR UPDATE` covers both arms because the checkpoint write is
    /// an upsert, so which one Postgres reaches depends on whether the projection
    /// has committed before.
    ///
    /// It stays armed for the life of this fixture instance, which is honest
    /// rather than convenient: the rule that arms it commits exactly once
    /// afterwards, and every rule gets its own fixture, so "fires once" and
    /// "fires from now on" are the same run.
    async fn arm_commit_fault(&self) {
        let pool = self.pool().await;
        pool.execute(COMMIT_FAULT_TRIGGER)
            .await
            .unwrap_or_else(|error| {
                panic!("a broken test environment, not a non-conformant adapter: {error}")
            });
    }
}

/// The commit-fault injection, as SQL.
///
/// A constant so that the dollar-quoted `plpgsql` body sits on its own rather
/// than inside a method: the body is the one piece of this file that is not Rust,
/// and burying it in an `unwrap_or_else` chain is how it stops being readable as
/// SQL.
#[cfg(all(feature = "projection-store", feature = "conformance"))]
const COMMIT_FAULT_TRIGGER: &str = concat!(
    "CREATE OR REPLACE FUNCTION projection_commit_fault() RETURNS trigger AS ",
    "$fault$ BEGIN RAISE EXCEPTION 'the fixture armed a commit fault'; END; $fault$ ",
    "LANGUAGE plpgsql;\n",
    "DROP TRIGGER IF EXISTS projection_commit_fault_trigger ON projection_checkpoint;\n",
    "CREATE TRIGGER projection_commit_fault_trigger ",
    "BEFORE INSERT OR UPDATE ON projection_checkpoint ",
    "FOR EACH ROW EXECUTE FUNCTION projection_commit_fault();",
);

/// The far end of PS-2's batch-shape axis: one backing store, any number of
/// [`LivePostgresProjectionStore`] handles.
///
/// A wrapper over [`PostgresProjectionFixture`] rather than a second copy of
/// it: the container, the schema-per-instance isolation, the pool sizing and
/// the commit-fault trigger are identical, because the *storage* is identical.
/// What differs is the store type handed out by `connect`, which is the whole
/// of what the axis is about.
///
/// The capabilities are declared here rather than delegated as constants,
/// because an associated `const` cannot be delegated in a way a reader can
/// check at a glance. They are the same three values for the same reasons,
/// and `READS_THROUGH_BATCH` — the one that differs between the two stores —
/// is not a fixture capability at all: it lives on the store's probe.
#[cfg(all(feature = "projection-store", feature = "conformance"))]
#[derive(Debug)]
pub(crate) struct LivePostgresProjectionFixture(PostgresProjectionFixture);

#[cfg(all(feature = "projection-store", feature = "conformance"))]
impl LivePostgresProjectionFixture {
    /// Mints a fresh, empty schema name for this instance.
    pub(crate) fn new() -> Self {
        Self(PostgresProjectionFixture::new())
    }

    /// This instance's pool, for a test that needs to drive raw SQL against the
    /// same schema its handles use.
    pub(crate) async fn pool_for_test(&self) -> PgPool {
        self.0.pool_for_test().await
    }
}

#[cfg(all(feature = "projection-store", feature = "conformance"))]
impl happenstance_testkit::ProjectionFixture for LivePostgresProjectionFixture {
    type Store = LivePostgresProjectionStore;

    /// A MUST, met the same way the buffered fixture meets it — and here the
    /// two handles' batches are two **open transactions on two backend
    /// sessions**, which is the sharpest form of the per-session hazard this
    /// capability exists to expose.
    const SECOND_HANDLE: Capability = Capability::SUPPORTED;

    /// Declined, for the buffered store's reason: the live store has no call
    /// that marks a projection protected either (#406).
    const RESET_REFUSAL: Capability = Capability::declined(
        "LivePostgresProjectionStore has no call that marks a projection \
         protected, so there is no projection it could decline to reset and \
         `reset` returns `Refused` on no path at all. This is a gap in scope, not \
         a judgement on the mechanism: happenstance-sqlite refuses through a \
         `projection_protection` table the caller writes with `protect_from_reset`, \
         and the same table here is tracked as #406",
    );

    /// Supported by the same trigger. What it exercises is sharper here: the
    /// checkpoint upsert fails inside a transaction whose read-model statements
    /// have **already reached the server**, so the rule is checking that the
    /// adapter really does roll those back rather than leave them committed.
    const COMMIT_FAULT: Capability = Capability::SUPPORTED;

    /// Supported by the same mechanism over the same schema: the shared pool
    /// is closed, which here also ends every backend session a live batch
    /// could have held, and the next `connect` opens a new one.
    const REOPEN: Capability = Capability::SUPPORTED;

    async fn connect(&self) -> Self::Store {
        LivePostgresProjectionStore::new(self.0.pool_for_test().await)
    }

    async fn reopen(&self) -> Reopened {
        self.0.close_pool().await;
        Reopened::Discarded
    }

    async fn arm_commit_fault(&self) {
        self.0.arm_commit_fault().await;
    }
}
