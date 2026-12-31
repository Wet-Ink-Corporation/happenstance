//! `NeonEventStore::remint_identity`, `migration::remint_statement`, and the
//! append's refusal when the identity row is absent (#104, ADR-0086), held
//! without an endpoint.
//!
//! What only an endpoint can answer, that an open handle stamps the re-minted
//! identity and that a restored, re-minted store issues no pair twice, is
//! `tests/remint.rs`, which CI's `live-neon` job runs.

use core::cell::RefCell;

use happenstance_core::{AppendCondition, AppendError, Event, EventStore, Query, StoreId};

use super::{NeonConfig, NeonError, Scripted};
use crate::event_store::NeonEventStore;
use crate::migration::remint_statement;
use crate::transport::{HttpResponse, NullTransport, SqlRequest, SqlTransport};

/// The identity the scripted re-mint answer carries.
const MINTED: StoreId = StoreId::from_bytes([0xAB; 16]);

/// [`MINTED`] as the endpoint renders `encode(v, 'base64')`, in the answer to
/// the re-mint statement.
const REMINTED: &[u8] = br#"{"fields":[],"command":"UPDATE","rowCount":1,"rows":[{"store_id":"q6urq6urq6urq6urq6urqw=="}]}"#;

fn config() -> NeonConfig {
    NeonConfig::default().with_schema("hs_1")
}

fn event() -> [Event; 1] {
    [Event::new("T", b"x".to_vec()).expect("a valid event type")]
}

/// A transport that keeps every request it is handed and answers each with
/// one body.
struct Recording {
    body: &'static [u8],
    sent: RefCell<Vec<SqlRequest>>,
}

impl Recording {
    fn answering(body: &'static [u8]) -> Self {
        Self {
            body,
            sent: RefCell::new(Vec::new()),
        }
    }
}

impl SqlTransport for &Recording {
    type Error = std::io::Error;

    fn round_trip(
        &self,
        request: SqlRequest,
    ) -> impl Future<Output = Result<HttpResponse, Self::Error>> {
        self.sent.borrow_mut().push(request);
        core::future::ready(Ok(HttpResponse::new(200, self.body)))
    }

    fn reads_settled(&self) -> impl Future<Output = ()> {
        core::future::ready(())
    }
}

/// The re-mint is migration 1's insert turned into an update of the configured
/// meta row, and nothing else: branch tooling runs this text as it stands.
///
/// Rejects an upsert, which would mint into a schema migration 1 never ran on,
/// and an unqualified table, which the `/sql` proxy resolves against whatever
/// backend it lands on.
#[test]
fn remint_statement_updates_the_configured_meta_row() {
    let statement = remint_statement(&config());

    assert_eq!(
        statement.query,
        r#"UPDATE "hs_1"."store_meta" SET v = uuid_send(gen_random_uuid()) WHERE k = 'store_id' RETURNING encode(v, 'base64') AS store_id"#
    );
    assert!(
        statement.params.is_empty(),
        "nothing to bind: {statement:?}"
    );
}

/// The crate root and the README print the default configuration's re-mint
/// for an operator to paste, and both copies are this text.
///
/// Rejects the statement and its documentation drifting apart, which would
/// hand an operator a re-mint the crate no longer runs.
#[test]
fn the_documented_remint_is_the_default_configurations() {
    let documented = r#"UPDATE "public"."store_meta" SET v = uuid_send(gen_random_uuid()) WHERE k = 'store_id' RETURNING encode(v, 'base64') AS store_id"#;

    assert_eq!(remint_statement(&NeonConfig::default()).query, documented);
    for (page, text) in [
        ("src/lib.rs", include_str!("../../lib.rs")),
        ("README.md", include_str!("../../../README.md")),
    ] {
        assert!(text.contains(documented), "{page} prints another re-mint");
    }
}

/// `remint_identity` sends that statement with the version check added, alone
/// and not read-only, and answers the identity the endpoint returned.
#[tokio::test]
async fn remint_identity_sends_the_statement_and_answers_the_minted_identity() {
    let transport = Recording::answering(REMINTED);
    let store = NeonEventStore::new(&transport, config());

    let minted = store
        .remint_identity()
        .await
        .expect("a body carrying a sixteen-byte identity decodes");

    assert_eq!(minted, MINTED);
    let sent = transport.sent.borrow();
    let [request] = sent.as_slice() else {
        panic!("one round trip, got {}", sent.len());
    };
    let [statement] = request.statements.as_slice() else {
        panic!("one statement, got {:?}", request.statements);
    };
    let documented = remint_statement(&config()).query;
    let (update, returning) = documented
        .split_once(" RETURNING ")
        .expect("the documented statement answers the identity");
    assert_eq!(
        statement.query,
        format!(
            "{update} AND {} RETURNING {returning}",
            store.at_this_version()
        ),
        "the documented statement, held to this build's schema version (#579)"
    );
    assert!(
        request.headers().is_empty(),
        "a write, so not marked read-only: {:?}",
        request.headers()
    );
}

/// An update that matched no row is a store with no identity row, and says so.
///
/// Rejects decoding the empty answer as a shape error, which would send an
/// operator to this crate's decoder rather than to migration 1.
#[tokio::test]
async fn remint_identity_without_an_identity_row_is_missing_identity() {
    let transport = Scripted::answering(
        200,
        br#"{"fields":[],"command":"UPDATE","rowCount":0,"rows":[]}"#,
    );
    let store = NeonEventStore::new(&transport, config());

    let refused = store
        .remint_identity()
        .await
        .expect_err("there was no row to re-mint");
    assert!(matches!(refused, NeonError::MissingIdentity), "{refused:?}");
}

/// A row that came back without the `store_id` column, or with it NULL, is a
/// shape error naming the column, not a missing identity row: the update
/// matched a row, so the store has one.
///
/// Rejects folding every unreadable answer into `MissingIdentity`, which would
/// send an operator to migration 1 for a decoder fault.
#[tokio::test]
async fn remint_identity_with_a_row_lacking_the_column_is_missing_column() {
    const ANSWERS: [&[u8]; 2] = [
        br#"{"fields":[],"command":"UPDATE","rowCount":1,"rows":[{"v":"AQIDBAUGBwgJCgsMDQ4PEA=="}]}"#,
        br#"{"fields":[],"command":"UPDATE","rowCount":1,"rows":[{"store_id":null}]}"#,
    ];
    for body in ANSWERS {
        let transport = Scripted::answering(200, body);
        let store = NeonEventStore::new(&transport, config());

        let refused = store
            .remint_identity()
            .await
            .expect_err("the answer carries no identity to decode");
        assert!(
            matches!(refused, NeonError::MissingColumn { column: "store_id" }),
            "{refused:?}"
        );
    }
}

/// Both appends go through a function that gives up where there is no identity
/// row, before it draws or inserts, so a store without one inserts nothing
/// rather than rows with a NULL origin. It answers whether the row was there.
///
/// Rejects the stamp alone, a scalar subquery that is NULL when the row is
/// absent and that the nullable `origin_store` column accepts.
#[test]
fn both_append_shapes_insert_only_where_the_identity_row_exists() {
    let store = NeonEventStore::new(NullTransport::new(), config());
    let condition = AppendCondition::new(Query::all());

    let unconditional = store.append_statement(&event(), None);
    let conditional = store.append_statement(&event(), Some(&condition));
    assert_eq!(unconditional.query, conditional.query);
    let called = r#""hs_1"."event_append"("#;
    assert!(conditional.query.contains(called), "{}", conditional.query);
    assert!(
        conditional.query.contains("identified::text AS identified"),
        "the answer reports whether the row exists: {}",
        conditional.query
    );

    let request = crate::migration::event_log_request(&config());
    let function = request
        .statements
        .iter()
        .map(|statement| &statement.query)
        .find(|query| query.contains(&format!("CREATE OR REPLACE FUNCTION {called}")))
        .expect("the migration installs it");
    let gives_up = function
        .find(
            "identified := EXISTS (SELECT 1 FROM \"hs_1\".\"store_meta\" WHERE k = 'store_id'); \
             IF NOT identified THEN RETURN; END IF;",
        )
        .expect("the append is guarded on the identity row");
    let inserts = function.find("INSERT INTO").expect("the append inserts");
    assert!(gives_up < inserts, "{function}");
}

/// An unconditional append that inserted nothing found no identity row, and
/// refuses as that.
///
/// Rejects answering `MissingColumn { column: "last" }`, which names this
/// crate's decoder as the culprit.
#[tokio::test]
async fn an_unconditional_append_that_inserts_nothing_is_missing_identity() {
    let transport = Scripted::answering(
        200,
        br#"{"fields":[],"command":"SELECT","rowCount":1,"rows":[{"identified":"false","violated":null,"last":null}]}"#,
    );
    let store = NeonEventStore::new(&transport, config());

    let refused = EventStore::append(&store, &event(), None)
        .await
        .expect_err("nothing was inserted");
    assert!(
        matches!(refused, AppendError::Store(NeonError::MissingIdentity)),
        "{refused:?}"
    );
}

/// A conditional append that found no identity row refuses as a missing
/// identity, whatever else its answer holds.
#[tokio::test]
async fn a_conditional_append_without_an_identity_row_is_missing_identity() {
    let transport = Scripted::answering(
        200,
        br#"{"fields":[],"command":"SELECT","rowCount":1,"rows":[{"identified":"false","violated":null,"last":null}]}"#,
    );
    let store = NeonEventStore::new(&transport, config());
    let condition = AppendCondition::new(Query::all());

    let refused = EventStore::append(&store, &event(), Some(&condition))
        .await
        .expect_err("nothing was inserted");
    assert!(
        matches!(refused, AppendError::Store(NeonError::MissingIdentity)),
        "{refused:?}"
    );
}

/// `store_id` needs no `sync` feature (#485): it sends the meta row's read
/// alone, marked read-only, and answers the identity the row holds.
///
/// Rejects a read that is not marked read-only, which a replica-routing proxy
/// could not send to a replica, and one that answers anything but the row.
#[tokio::test]
async fn store_id_reads_the_meta_row_read_only_and_answers_it() {
    let transport = Recording::answering(
        br#"{"fields":[],"command":"SELECT","rowCount":1,"rows":[{"v":"q6urq6urq6urq6urq6urqw=="}]}"#,
    );
    let store = NeonEventStore::new(&transport, config());

    let id = store.store_id().await.expect("the row decodes");

    assert_eq!(id, MINTED);
    let sent = transport.sent.borrow();
    let [request] = sent.as_slice() else {
        panic!("one round trip, got {}", sent.len());
    };
    let [statement] = request.statements.as_slice() else {
        panic!("one statement, got {:?}", request.statements);
    };
    assert_eq!(
        statement.query,
        format!(
            r#"SELECT encode(v, 'base64') AS v FROM "hs_1"."store_meta" WHERE k = 'store_id' AND "hs_1"."event_schema_check"({})"#,
            crate::migration::SCHEMA_VERSION
        )
    );
    assert!(request.read_only, "a read, so marked read-only");
}

/// A store with no identity row says so through `store_id`, rather than
/// answering a shape error that would send an operator to this crate.
#[tokio::test]
async fn store_id_without_an_identity_row_is_missing_identity() {
    let transport = Scripted::answering(
        200,
        br#"{"fields":[],"command":"SELECT","rowCount":0,"rows":[]}"#,
    );
    let store = NeonEventStore::new(&transport, config());

    let refused = store.store_id().await.expect_err("there is no row");
    assert!(matches!(refused, NeonError::MissingIdentity), "{refused:?}");
}

/// A conditional append that wrote nothing while it saw the identity row and no
/// conflict is neither outcome, and is not blamed on the row either.
///
/// Rejects folding every empty insert into `MissingIdentity`: a guard that
/// silently matched nothing would then send an operator to re-run a migration
/// that is already there.
#[tokio::test]
async fn an_empty_insert_beside_an_identity_row_stays_a_shape_error() {
    let transport = Scripted::answering(
        200,
        br#"{"fields":[],"command":"SELECT","rowCount":1,"rows":[{"identified":"true","violated":null,"last":null}]}"#,
    );
    let store = NeonEventStore::new(&transport, config());
    let condition = AppendCondition::new(Query::all());

    let refused = EventStore::append(&store, &event(), Some(&condition))
        .await
        .expect_err("nothing was inserted");
    assert!(
        matches!(
            refused,
            AppendError::Store(NeonError::MissingColumn { column: "last" })
        ),
        "{refused:?}"
    );
}
