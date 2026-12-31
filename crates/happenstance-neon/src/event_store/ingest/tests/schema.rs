//! The schema version against the live endpoint (#579): what a store and the
//! migration request do with a schema that is older than this build or newer
//! than it.
//!
//! Twinned with `happenstance-postgres`'s tests of the same name. Here, beside
//! the other upgrade tests, because the assertion that matters is made of
//! **every** operation, the ones behind `sync` included.

use core::num::NonZeroUsize;

use happenstance_core::{AppendError, EventStore, Query, ReadOptions, collect};
use happenstance_sync::{
    Classify, FailureClass, IngestError, IngestGroup, IngestStore, PeerLimits, SyncPeer,
    WriteGroupStore,
};

use super::endpoint::{LiveTransport, LiveTransportError, empty_schema, execute, fresh_schema};
use super::{append, event, id, ingest, peer, select, shipped};
use crate::config::NeonConfig;
use crate::error::NeonError;
use crate::event_store::{NeonEventStore, NeonPeerError, NeonSyncPeer, decode_body};
use crate::migration::{self, MIGRATION_1, MIGRATION_3, SCHEMA_VERSION};
use crate::transport::{SqlRequest, SqlStatement, SqlTransport};

type Refusal = NeonError<LiveTransportError>;

/// The `INSERT` `0.8.0` sends, frozen: it names no `xact_id`, and so takes
/// migration 1's column default.
fn insert_from_0_8(config: &NeonConfig) -> SqlRequest {
    SqlRequest::single(SqlStatement::new(format!(
        "INSERT INTO {table} (position, event_type, data, metadata, tags, origin_store, \
         origin_position, recorded_at, write_group) \
         SELECT p, 'Legacy', '\\x00'::bytea, NULL, '{{}}', \
         (SELECT v FROM {meta} WHERE k = 'store_id'), p, 1, p \
         FROM (SELECT nextval({sequence}) AS p) s",
        table = config.qualified_event(),
        meta = config.qualified_meta(),
        sequence = config.sequence_literal(),
    )))
}

/// A schema `0.8.0` migrated, holding one event it wrote.
async fn schema_from_0_8() -> (NeonConfig, LiveTransport) {
    let (config, transport) = empty_schema().await;
    for request in [
        migration::request(MIGRATION_1, &config),
        migration::request(MIGRATION_3, &config),
        migration::removal_record_request(&config),
        insert_from_0_8(&config),
    ] {
        execute(&transport, request, "a schema and an append from 0.8.0").await;
    }
    (config, transport)
}

/// Leaves the schema as a build that knows one more migration would.
async fn as_a_newer_build_leaves_it(config: &NeonConfig, transport: &LiveTransport) {
    let statement = SqlStatement::new(format!(
        "UPDATE {} SET v = int4send({}) WHERE k = 'schema_version'",
        config.qualified_meta(),
        SCHEMA_VERSION + 1
    ));
    execute(
        transport,
        SqlRequest::single(statement),
        "a newer build's version row",
    )
    .await;
}

/// Everything about the schema a refusal must leave alone: the version row,
/// the event count, and whether `xact_id` has a default.
async fn state(store: &NeonEventStore<LiveTransport>) -> serde_json::Value {
    let config = store.config();
    select(
        store,
        format!(
            "SELECT (SELECT encode(v, 'hex') FROM {meta} WHERE k = 'schema_version') AS version, \
             (SELECT count(*)::text FROM {event}) AS events, \
             (SELECT atthasdef FROM pg_attribute \
              WHERE attrelid = {literal}::regclass AND attname = 'xact_id') AS defaulted",
            meta = config.qualified_meta(),
            event = config.qualified_event(),
            literal = crate::config::quote_literal(&config.qualified_event()),
        ),
    )
    .await
    .rows
    .first()
    .cloned()
    .expect("a SELECT without a FROM answers one row")
}

/// What each operation answered.
async fn every_operation(
    store: &NeonEventStore<LiveTransport>,
) -> Vec<(&'static str, Option<Refusal>)> {
    let events = [event("Local", "refused")];
    let incoming = [shipped(id(peer(7), 1), 1, event("Foreign", "refused"))];
    let groups = [IngestGroup::new(&incoming, &[])];
    let page = NonZeroUsize::MIN.saturating_add(7);
    let guard = happenstance_core::AppendCondition::new(Query::all());
    let limits = PeerLimits::minimum();
    let pull = NeonSyncPeer::with_limits(store.clone(), limits)
        .pull(None)
        .await
        .err()
        .map(|error| match error {
            NeonPeerError::Read(error) => error,
            other => panic!("a pull answered {other:?}"),
        });
    let appended = |condition: Option<happenstance_core::AppendCondition>| {
        let events = events.clone();
        async move {
            match EventStore::append(store, &events, condition.as_ref()).await {
                Ok(_) => None,
                Err(AppendError::Store(error)) => Some(error),
                Err(other) => panic!("append answered {other:?}"),
            }
        }
    };
    vec![
        ("a pull through the sync peer", pull),
        (
            "read",
            collect(EventStore::read(store, &Query::all(), ReadOptions::new()))
                .await
                .err(),
        ),
        ("head", EventStore::head(store).await.err()),
        (
            "contains_event_id",
            EventStore::contains_event_id(store, id(peer(9), 1))
                .await
                .err(),
        ),
        ("store_id", store.store_id().await.err()),
        ("remint_identity", store.remint_identity().await.err()),
        ("watermark", IngestStore::watermark(store).await.err()),
        (
            "read_groups",
            WriteGroupStore::read_groups(store, None, page).await.err(),
        ),
        ("a guarded append", appended(Some(guard)).await),
        ("append", appended(None).await),
        (
            "ingest",
            match ingest(store, &groups).await {
                Ok(_) => None,
                Err(IngestError::Store(error)) => Some(error),
                Err(other) => panic!("ingest answered {other:?}"),
            },
        ),
    ]
}

/// A schema `0.8` left records no version: every operation refuses it as
/// needing migration and none writes. The one migration request brings it up to
/// date with its event kept, and then the same handle works.
///
/// Rejects a check left out of any one statement, and a reading of the absent
/// check function as an ordinary SQL error.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn every_operation_refuses_a_schema_from_0_8_until_it_is_migrated() {
    let (config, transport) = schema_from_0_8().await;
    let store = NeonEventStore::new(transport.clone(), config.clone());
    let before = state(&store).await;

    for (operation, answer) in every_operation(&store).await {
        assert!(
            matches!(
                answer,
                Some(NeonError::SchemaNeedsMigration {
                    found: None,
                    required: SCHEMA_VERSION,
                })
            ),
            "{operation} answered {answer:?}"
        );
    }
    assert_eq!(state(&store).await, before, "a refusal writes nothing");

    execute(
        &transport,
        migration::event_log_request(&config),
        "the migration",
    )
    .await;
    let migrated = state(&store).await;
    assert_eq!(migrated["version"], "00000004");
    assert_eq!(migrated["defaulted"], false);
    assert_eq!(migrated["events"], "1", "the event is kept");
    let condition = happenstance_core::AppendCondition::new(Query::all());
    assert!(
        matches!(
            EventStore::append(&store, &[event("Local", "x")], Some(&condition)).await,
            Err(AppendError::ConditionViolated(_))
        ),
        "a guard sees the older build's event"
    );
    append(&store, &[event("Local", "after")]).await;
}

/// A schema from before write groups is refused the same way. An append and a
/// group read name a column it lacks, and the server answers that before it
/// looks up the check.
///
/// Rejects taking the answer about the column for the answer.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn every_operation_refuses_a_schema_from_before_write_groups() {
    let (config, transport) = empty_schema().await;
    execute(
        &transport,
        migration::request(MIGRATION_1, &config),
        "migration 1 alone",
    )
    .await;
    let store = NeonEventStore::new(transport, config);

    for (operation, answer) in every_operation(&store).await {
        assert!(
            matches!(
                answer,
                Some(NeonError::SchemaNeedsMigration {
                    found: None,
                    required: SCHEMA_VERSION,
                })
            ),
            "{operation} answered {answer:?}"
        );
    }
}

/// Every process may send the migration at its start, so many at once all
/// succeed.
///
/// Rejects a batch with no lock around it: two take the same tables' locks in
/// different orders, and the server ends one as a deadlock victim.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn migrating_from_many_processes_at_once_succeeds() {
    let (config, transport) = fresh_schema().await;
    let mut migrating = tokio::task::JoinSet::new();
    for _ in 0..8 {
        // Each task owns what it uses for as long as it runs.
        let (config, transport) = (config.clone(), transport.clone());
        migrating.spawn(async move {
            for _ in 0..5 {
                execute(
                    &transport,
                    migration::event_log_request(&config),
                    "a migration beside others",
                )
                .await;
            }
        });
    }
    migrating.join_all().await;
}

/// The same refusal against an **empty** log, where a check the planner put
/// beneath the scan would never run.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn every_operation_refuses_a_newer_schema_and_so_does_the_migration() {
    let (config, transport) = fresh_schema().await;
    let store = NeonEventStore::new(transport.clone(), config.clone());
    as_a_newer_build_leaves_it(&config, &transport).await;
    let before = state(&store).await;

    for (operation, answer) in every_operation(&store).await {
        let refused = matches!(
            answer,
            Some(NeonError::UnsupportedSchemaVersion {
                found,
                supported: SCHEMA_VERSION,
            }) if found == SCHEMA_VERSION + 1
        );
        assert!(refused, "{operation} answered {answer:?}");
        assert!(
            answer.is_some_and(|error| error.class() == FailureClass::Stop),
            "{operation}: no retry cures a schema"
        );
    }

    let response = transport
        .round_trip(migration::event_log_request(&config))
        .await
        .expect("the endpoint answers");
    let refusal = decode_body::<LiveTransportError>(&response, config.max_response_bytes);
    assert!(
        matches!(
            refusal,
            Err(NeonError::UnsupportedSchemaVersion { found, .. }) if found == SCHEMA_VERSION + 1
        ),
        "the migration answered {refusal:?}"
    );
    assert_eq!(state(&store).await, before, "nothing was changed");
}

/// A newer schema is refused as one even where the guard is violated: the
/// version decides before the condition does.
///
/// Rejects a check the server may skip because the guard beside it has already
/// answered: the caller would be told to decide again, by a store that must not
/// write here at all.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_newer_schema_is_refused_before_a_violated_guard_is_reported() {
    let (config, transport) = fresh_schema().await;
    let store = NeonEventStore::new(transport.clone(), config.clone());
    append(&store, &[event("Local", "conflicting")]).await;
    as_a_newer_build_leaves_it(&config, &transport).await;

    let condition = happenstance_core::AppendCondition::new(Query::all());
    let answer = EventStore::append(&store, &[event("Local", "x")], Some(&condition)).await;

    assert!(
        matches!(
            answer,
            Err(AppendError::Store(
                NeonError::UnsupportedSchemaVersion { .. }
            ))
        ),
        "{answer:?}"
    );
}

/// Sent twice, the migration changes nothing the second time, and the log
/// between the two is untouched.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn the_migration_is_idempotent_over_a_log_in_use() {
    let (config, transport) = fresh_schema().await;
    let store = NeonEventStore::new(transport.clone(), config.clone());
    append(&store, &[event("Local", "one"), event("Local", "two")]).await;
    let before = state(&store).await;
    let identity = store.store_id().await.expect("a migrated store has one");

    execute(
        &transport,
        migration::event_log_request(&config),
        "the migration again",
    )
    .await;

    assert_eq!(state(&store).await, before);
    assert_eq!(
        store.store_id().await.expect("a migrated store has one"),
        identity
    );
}

/// A `0.8` writer fails against a migrated schema, whole, and writes again once
/// the default is given back: the rollback the upgrade note promises.
///
/// Rejects a migration that leaves the default standing.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_writer_from_0_8_fails_until_the_default_is_given_back() {
    let (config, transport) = fresh_schema().await;
    let store = NeonEventStore::new(transport.clone(), config.clone());

    let response = transport
        .round_trip(insert_from_0_8(&config))
        .await
        .expect("the endpoint answers");
    let refusal = decode_body::<LiveTransportError>(&response, config.max_response_bytes);
    assert!(
        matches!(&refusal, Err(NeonError::Sql(sql)) if sql.code.as_deref() == Some("23502")),
        "not_null_violation, and not {refusal:?}"
    );
    assert_eq!(state(&store).await["events"], "0");

    let rollback = SqlStatement::new(format!(
        "ALTER TABLE {} ALTER COLUMN xact_id SET DEFAULT pg_current_xact_id()",
        config.qualified_event()
    ));
    execute(&transport, SqlRequest::single(rollback), "the rollback").await;
    execute(&transport, insert_from_0_8(&config), "0.8.0's append").await;
    assert_eq!(state(&store).await["events"], "1");
}
