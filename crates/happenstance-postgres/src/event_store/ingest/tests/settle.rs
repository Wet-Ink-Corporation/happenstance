//! Waiting for the visibility frontier, so a live test may read what it has
//! just written.
//!
//! A read of this store stops below the oldest transaction still open anywhere
//! on the server, and not only in this schema or this database. So a read
//! straight after a write answers without it whenever anything else is running:
//! another test binary, a session in another database, an autovacuum worker.
//! That is the store working as documented, and the reason the event-store
//! suite asks its fixture to settle before it reads (CF-42). #809 is what the
//! tests here did without it: one of them failed in the merge queue on a change
//! that touched no Postgres code.
//!
//! There are two ways in, and each waits for the same thing. [`settle`] is for
//! a test that reads by hand; `log` in the parent module and `read` in
//! `groups.rs` call it first. [`SettledStore`] is for the conformance families,
//! whose rules write and read through a store they are handed and have no step
//! to wait in.
//!
//! A test about the frontier *itself* must not wait before the read it judges.
//! `writers.rs` holds transactions open on purpose and reads the bare store,
//! and waits only where it expects every row to be below the frontier.

use core::num::NonZeroUsize;
use std::time::Duration;

use futures_core::Stream;
use happenstance_core::{
    AppendCondition, AppendError, Event, EventId, Query, ReadOptions, SendEventStore,
    SequencePosition, SequencedEvent, StoreId,
};
use happenstance_sync::{
    GroupPage, IngestError, IngestGroup, Ingested, SendIngestStore, SendWriteGroupStore, Watermark,
};
use sqlx::PgPool;

use crate::error::PostgresEventStoreError;
use crate::event_store::PostgresEventStore;

/// Whether every row in this schema's `event` is below the frontier.
///
/// Twinned in `tests/support/mod.rs`, which a library test cannot name: change
/// both. Written out rather than taken from the adapter for the reason given
/// there: the adapter's own predicate is what the tests check.
const SETTLE_PROBE: &str = "SELECT NOT EXISTS (SELECT 1 FROM event WHERE position > \
     coalesce((SELECT max(position) FROM event WHERE age(xmin) > \
     age(((pg_snapshot_xmin(pg_current_snapshot())::text::numeric % 4294967296)::text)::xid)), 0))";

/// Twinned in `tests/support/mod.rs`, which gives the reason for thirty
/// seconds: change both.
const SETTLE_DEADLINE: Duration = Duration::from_secs(30);
/// The first pause between two probes. Each pause doubles.
const SETTLE_FIRST_PAUSE: Duration = Duration::from_millis(1);
/// The longest pause between two probes.
const SETTLE_PAUSE_CEILING: Duration = Duration::from_millis(100);

/// One [`SETTLE_PROBE`] of `pool`'s schema. `true` on an empty table.
///
/// # Panics
///
/// When the server cannot answer it: a broken test environment.
async fn frontier_passes_every_row(pool: &PgPool) -> bool {
    sqlx::query_scalar(SETTLE_PROBE)
        .fetch_one(pool)
        .await
        .unwrap_or_else(|error| {
            panic!("a broken test environment: `{SETTLE_PROBE}` failed ({error})")
        })
}

/// Waits until every row in `pool`'s schema is below the frontier, and says
/// whether that came within [`SETTLE_DEADLINE`].
///
/// For a test whose own claim is that the frontier passes, so that a failure
/// can name that claim. Anything else wants [`settle`].
///
/// It holds no connection while it pauses, so a pool of one can settle.
///
/// # Panics
///
/// When the server cannot answer the probe.
pub(super) async fn settles(pool: &PgPool) -> bool {
    let settled = async {
        let mut pause = SETTLE_FIRST_PAUSE;
        while !frontier_passes_every_row(pool).await {
            tokio::time::sleep(pause).await;
            pause = pause.saturating_mul(2).min(SETTLE_PAUSE_CEILING);
        }
    };
    tokio::time::timeout(SETTLE_DEADLINE, settled).await.is_ok()
}

/// Waits until every row in `pool`'s schema is below the frontier, so the next
/// read of a store there shows all of them.
///
/// The frontier of a log that is only appended to never moves back, so a row
/// this has waited for stays visible.
///
/// # Panics
///
/// When the frontier has not passed every row within [`SETTLE_DEADLINE`], which
/// a caller holding a transaction open itself will reach.
pub(super) async fn settle(pool: &PgPool) {
    assert!(
        settles(pool).await,
        "a broken test environment: the visibility frontier did not pass this schema's rows \
         within {SETTLE_DEADLINE:?}. A transaction open on the server holds it back."
    );
}

/// A [`PostgresEventStore`] whose writes return once the next read shows them.
///
/// Every method is the store's own, and each write that lands then settles, so
/// a rule judges the real store and only waits longer. A write that fails does
/// not settle, because it wrote nothing.
///
/// The wait hides one wrong store: one whose write returns while its own
/// transaction is still open and ends within [`SETTLE_DEADLINE`]. The
/// event-store suite hides the same one where it settles (CF-42).
///
/// A newtype in test code, not a mode of the store: read-your-own-writes is
/// what this adapter does not promise, and a switch for it beside the real
/// reads could be reached by something that ships.
#[derive(Debug, Clone)]
pub(super) struct SettledStore(PostgresEventStore);

impl SettledStore {
    /// A settling handle onto the store in `pool`'s schema.
    pub(super) fn new(pool: PgPool) -> Self {
        Self(PostgresEventStore::new(pool))
    }
}

impl SendEventStore for SettledStore {
    type Error = PostgresEventStoreError;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> + Send {
        SendEventStore::read(&self.0, query, options)
    }

    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        let appended = SendEventStore::append(&self.0, events, condition).await?;
        settle(self.0.pool()).await;
        Ok(appended)
    }

    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        SendEventStore::head(&self.0).await
    }

    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        SendEventStore::contains_event_id(&self.0, id).await
    }
}

impl SendIngestStore for SettledStore {
    type Error = PostgresEventStoreError;

    async fn store_id(&self) -> Result<StoreId, Self::Error> {
        SendIngestStore::store_id(&self.0).await
    }

    async fn ingest(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<Self::Error>> {
        let ingested = SendIngestStore::ingest(&self.0, groups).await?;
        settle(self.0.pool()).await;
        Ok(ingested)
    }

    async fn watermark(&self) -> Result<Watermark, Self::Error> {
        SendIngestStore::watermark(&self.0).await
    }
}

impl SendWriteGroupStore for SettledStore {
    type Error = <PostgresEventStore as SendWriteGroupStore>::Error;

    async fn read_groups(
        &self,
        after: Option<SequencePosition>,
        max_events: NonZeroUsize,
    ) -> Result<GroupPage, Self::Error> {
        SendWriteGroupStore::read_groups(&self.0, after, max_events).await
    }
}

/// How long the watcher waits to see a rule's rows held above the frontier.
///
/// Inside [`SETTLE_DEADLINE`], so a watcher that gives up releases the holder
/// while the rule can still finish, and the test reports that rather than a
/// settle that timed out.
const WATCH_LIMIT: Duration = Duration::from_secs(20);

/// The pause between two of the watcher's probes.
const WATCH_PAUSE: Duration = Duration::from_millis(10);

/// How much longer the frontier is held once the rule's rows are seen above it.
///
/// Long enough that a rule which does not settle has read by then, and fails.
/// Released at once, such a rule can read after the release and pass, which the
/// interleaving rule did. A fixture that settles passes whatever this is.
const HELD_FOR: Duration = Duration::from_millis(250);

/// Runs `rule` while another schema's transaction holds the frontier back, and
/// releases that transaction once the rule's own rows are seen held above it.
///
/// `rule` is handed a sender for its fixture's pool, which is what the watcher
/// probes. Seeing the rows held is what stops this passing with nothing held: a
/// rule that wrote nothing never shows it, and the assertion below says so. It
/// does not say who holds them: that the holder is among them rests on its own
/// query for an id having succeeded.
///
/// # Panics
///
/// When the rows were never seen held, or the environment is broken.
async fn behind_a_held_frontier<T>(
    rule: impl AsyncFnOnce(tokio::sync::watch::Sender<Option<PgPool>>) -> T,
) -> T {
    let other = super::server::empty_pool().await;
    let mut holder = other
        .begin()
        .await
        .expect("a broken test environment: the holder could not begin");
    // Taking an id is what holds the frontier. A transaction that has only read
    // has none, and `pg_snapshot_xmin` passes it by.
    sqlx::query("SELECT pg_current_xact_id()")
        .execute(&mut *holder)
        .await
        .expect("a broken test environment: the holder could not take an id");

    let (sender, mut receiver) = tokio::sync::watch::channel(None::<PgPool>);
    // A task of its own, joined below, because the rule's future need not be
    // `Send` and so cannot be the one that is spawned.
    let release = tokio::spawn(async move {
        let watched = tokio::time::timeout(WATCH_LIMIT, async {
            // Cloned out, so no borrow of the channel is held across an await.
            let opened = receiver
                .wait_for(Option::is_some)
                .await
                .ok()
                .and_then(|pool| pool.clone());
            let Some(pool) = opened else { return false };
            while frontier_passes_every_row(&pool).await {
                tokio::time::sleep(WATCH_PAUSE).await;
            }
            tokio::time::sleep(HELD_FOR).await;
            true
        })
        .await;
        let released = holder.rollback().await;
        (matches!(watched, Ok(true)), released)
    });

    let outcome = rule(sender).await;
    let (held, released) = release.await.expect("the holder's task panicked");
    released.expect("a broken test environment: the holder could not roll back");
    assert!(
        held,
        "the rule's rows were never seen above the frontier, so its passing proves nothing"
    );
    outcome
}

/// #809, on the rule that failed: a transaction open in another schema does not
/// fail an ingest rule, because the fixture's store settles.
///
/// Rejects a fixture that hands the rule the bare store: the rule reads before
/// the holder is released and reports the event it wrote as *"held nowhere"*.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn an_ingest_rule_passes_behind_another_schemas_transaction() {
    let outcome = behind_a_held_frontier(async |opened| {
        happenstance_sync_testkit::ingest_rules::ingested_events_land_above_the_local_head(
            async || {
                let fixture = super::family::PostgresIngestFixture::new();
                opened.send_replace(Some(fixture.pool().await.clone()));
                fixture
            },
        )
        .await
    })
    .await;

    assert_eq!(outcome, Ok(happenstance_testkit::RuleOutcome::Ran));
}

/// The same for the sync family, whose peer reads the store's write groups and
/// whose fixture is another type.
///
/// Rejects a peer over the bare store: its pull answers without what was just
/// pushed.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn a_sync_rule_passes_behind_another_schemas_transaction() {
    let outcome = behind_a_held_frontier(async |opened| {
        happenstance_sync_testkit::rules::round_trip_preserves_the_whole_log(async || {
            let fixture = super::peer_family::PostgresPeerFixture::new();
            opened.send_replace(Some(fixture.pool().await));
            fixture
        })
        .await
    })
    .await;

    assert_eq!(outcome, Ok(happenstance_testkit::RuleOutcome::Ran));
}

/// The same for two writers whose positions interleave, which the write-group
/// fixture commits itself and not through a store.
///
/// Rejects a fixture that settles only what its store wrote.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn an_interleaved_write_group_rule_passes_behind_another_schemas_transaction() {
    let outcome = behind_a_held_frontier(async |opened| {
        happenstance_sync_testkit::write_group_rules::interleaved_appends_read_back_whole_in_first_order(
            async || {
                let fixture = super::family::PostgresIngestFixture::new();
                opened.send_replace(Some(fixture.pool().await.clone()));
                fixture
            },
        )
        .await
    })
    .await;

    assert_eq!(outcome, Ok(happenstance_testkit::RuleOutcome::Ran));
}
