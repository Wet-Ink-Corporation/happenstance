//! Migration 5's other half (#587, ADR-0121): the functions every write goes
//! through, and the one every read's frontier asks.
//!
//! `happenstance-postgres`'s `migrations/0005_schema_version.sql` carries the
//! argument in full, and each function here has a counterpart there. In short:
//!
//! **Position order is visibility order (ES-10).** `nextval` hands out positions
//! outside the transaction, so every writer takes its transaction id, then draws
//! its positions, then writes its rows in a SUBTRANSACTION, whose newer id
//! Postgres stores on each row as `xmin`. A committed row whose `xmin` is below
//! every running transaction then has nothing beneath it still to come: whoever
//! drew a lower position took its id before that, and has finished. Nothing else
//! may update a row while a writer runs, because the row then takes the id of
//! whoever updated it, which may be older than its draw.
//!
//! **An append condition holds until its append commits (ES-25).** A writer
//! takes a shared lock for each event type and tag it writes, and a guard takes
//! the same locks exclusively. So a writer a guard could see has committed, and
//! the guard sees it, or waits.
//!
//! Built here rather than read from `migrations/`, for the reason
//! [`version`](super::version) is. All of them run as the caller, and every
//! name in them is qualified, because this endpoint has no `search_path` to
//! place a bare one with. The two adapters derive their locks alike, so they
//! exclude each other's writers over one table.

use super::dollar_tag;
use super::version::qualified_check;
use crate::config::{NeonConfig, quote_ident, quote_literal};
use crate::insert_sql;
use crate::transport::SqlStatement;

/// The SQLSTATE the append function refuses any isolation level above `READ
/// COMMITTED` with: its guard would be read on a snapshot older than its locks.
pub(crate) const WRONG_ISOLATION_SQLSTATE: &str = "HS003";

/// One of these functions, quoted and schema-qualified: `{event_table}_{name}`
/// in the configured schema, as the removal record's is named.
fn qualified(config: &NeonConfig, name: &str) -> String {
    format!(
        "{}.{}",
        quote_ident(&config.schema),
        quote_ident(&format!("{}_{name}", config.event_table))
    )
}

/// `(written xid, seen pg_snapshot) -> boolean`: whether a visible row's `xmin`
/// is older than every transaction running in the snapshot.
pub(crate) fn qualified_settled(config: &NeonConfig) -> String {
    qualified(config, "settled")
}

/// One append, whole.
pub(crate) fn qualified_append(config: &NeonConfig) -> String {
    qualified(config, "append")
}

/// What an ingest does before its first row: the locks and the draw.
#[cfg(feature = "sync")]
pub(crate) fn qualified_begin_ingest(config: &NeonConfig) -> String {
    qualified(config, "begin_ingest")
}

/// The five functions, each one whole statement, in an order each may be
/// created in.
pub(super) fn statements(config: &NeonConfig) -> [SqlStatement; 5] {
    [
        settled(config),
        take_keys(config),
        draw(config),
        append(config),
        begin_ingest(config),
    ]
}

/// `CREATE OR REPLACE FUNCTION {head}` over `body`, under a dollar-quote tag no
/// configured name in either can close.
fn function(tag: &str, head: &str, body: &str) -> SqlStatement {
    let head = format!("CREATE OR REPLACE FUNCTION {head} AS ");
    let tag = dollar_tag(tag, &[&head, body]);
    SqlStatement::new(format!("{head}{tag}{body}{tag}"))
}

/// `xmin` is 32 bits, wraps, and keeps its value once its row is frozen, so it
/// is not compared for age: that hides a log nobody has written to for two
/// billion transactions. This asks whether it is among the ids that were
/// unfinished or newer, from the snapshot's `xmin` up to its `xmax`, which has
/// one answer wherever the counter stands.
fn settled(config: &NeonConfig) -> SqlStatement {
    function(
        "settled",
        &format!(
            "{}(written xid, seen pg_snapshot) RETURNS boolean \
             LANGUAGE sql IMMUTABLE PARALLEL SAFE",
            qualified_settled(config)
        ),
        " SELECT mod(4294967296 + written::text::bigint \
         - mod(pg_snapshot_xmin(seen)::text::bigint, 4294967296), 4294967296) \
         >= pg_snapshot_xmax(seen)::text::bigint - pg_snapshot_xmin(seen)::text::bigint ",
    )
}

/// Takes the locks one write needs, in key order, so that no two writers can
/// wait for each other. Every write also takes `*`, shared. One that needs more
/// keys than half of `max_locks_per_transaction`, and a guard on every event,
/// take `*` alone and exclusively.
fn take_keys(config: &NeonConfig) -> SqlStatement {
    function(
        "keys",
        &format!(
            "{}(guarded text[], new_types text[], new_tags text[]) RETURNS void \
             LANGUAGE plpgsql VOLATILE",
            qualified(config, "take_keys")
        ),
        &format!(
            " DECLARE \
             log CONSTANT bigint := {event_literal}::regclass::oid::bigint; \
             every CONSTANT bigint := hashtextextended('*', log); \
             wanted bigint[]; \
             exclusively boolean[]; \
             BEGIN \
             SELECT array_agg(key ORDER BY key), array_agg(exclusive ORDER BY key) \
             INTO wanted, exclusively \
             FROM (SELECT hashtextextended(name, log) AS key, bool_or(held) AS exclusive \
             FROM (SELECT '*' AS name, false AS held \
             UNION ALL SELECT unnest(guarded), true \
             UNION ALL SELECT 'type:' || unnest(new_types), false \
             UNION ALL SELECT 'tag:' || unnest(new_tags), false) AS names \
             GROUP BY 1) AS keys; \
             IF '*' = ANY (guarded) \
             OR cardinality(wanted) > current_setting('max_locks_per_transaction')::integer / 2 \
             THEN PERFORM pg_advisory_xact_lock(every); RETURN; END IF; \
             FOR i IN 1 .. cardinality(wanted) LOOP \
             IF exclusively[i] THEN PERFORM pg_advisory_xact_lock(wanted[i]); \
             ELSE PERFORM pg_advisory_xact_lock_shared(wanted[i]); END IF; \
             END LOOP; END ",
            event_literal = quote_literal(&config.qualified_event()),
        ),
    )
}

/// Takes the transaction id and then draws `wanted` positions, in that order,
/// with no other writer's between them.
///
/// A reader stops at a position, so a batch with another writer's position
/// inside it could be read in part. So a draw is made beside other draws, and
/// looked at: one that another cut into is thrown away, which leaves a gap, and
/// made again alone. One cut into even then fails: something draws without this
/// function, or the sequence was altered. The lock is given back before this
/// returns, by rolling back the subtransaction it was taken in, which `nextval`
/// and the variables survive.
fn draw(config: &NeonConfig) -> SqlStatement {
    function(
        "draw",
        &format!(
            "{}(wanted integer) RETURNS bigint[] LANGUAGE plpgsql VOLATILE",
            qualified(config, "draw")
        ),
        &format!(
            " DECLARE \
             line CONSTANT bigint := hashtextextended('draw', {event_literal}::regclass::oid::bigint); \
             alone boolean; \
             drawn bigint[]; BEGIN \
             PERFORM pg_current_xact_id(); \
             FOREACH alone IN ARRAY ARRAY[false, true] LOOP \
             BEGIN \
             IF alone THEN PERFORM pg_advisory_xact_lock(line); \
             ELSE PERFORM pg_advisory_xact_lock_shared(line); END IF; \
             SELECT coalesce(array_agg(nextval({sequence})), '{{}}') INTO drawn \
             FROM generate_series(1, wanted); \
             RAISE EXCEPTION 'drawn' USING ERRCODE = 'HS004'; \
             EXCEPTION WHEN SQLSTATE 'HS004' THEN NULL; END; \
             IF wanted < 2 OR drawn[wanted] - drawn[1] = wanted - 1 THEN RETURN drawn; END IF; \
             END LOOP; \
             RAISE EXCEPTION 'the position sequence did not give % consecutive positions', wanted \
             USING ERRCODE = '55000', HINT = 'Draw positions only with the draw function, \
             and leave the sequence with INCREMENT 1 and CACHE 1.'; END ",
            event_literal = quote_literal(&config.qualified_event()),
            sequence = config.sequence_literal(),
        ),
    )
}

/// One append in one call: the locks, the version, the identity, the condition,
/// the draw and the rows. A lock is then held for the server's work and one
/// commit, and never for a round trip.
///
/// `guard` is a query for the highest position that violates the condition,
/// with its values in `guard_values` as its one parameter; `guarded` names what
/// it locks. A violated guard returns before anything is drawn or written, and
/// so does a store with no identity row.
///
/// `VOLATILE` is what makes the guard right: each statement takes a new
/// snapshot, so the guard is read after its locks are held. That is true at
/// `READ COMMITTED` only, and at any higher level this refuses.
fn append(config: &NeonConfig) -> SqlStatement {
    let insert = insert_sql::insert(
        config,
        &insert_sql::unpacked("new_events", ""),
        &insert_sql::numbered("drawn", "0"),
        &format!("{}, drawn[1]", insert_sql::local_origin(config)),
        "",
    );
    function(
        "append",
        &format!(
            "{}(required integer, guarded text[], guard text, guard_values text[], \
             new_events jsonb, OUT identified boolean, OUT violated bigint, OUT last bigint) \
             LANGUAGE plpgsql VOLATILE",
            qualified_append(config)
        ),
        &format!(
            " DECLARE drawn bigint[]; BEGIN \
             IF current_setting('transaction_isolation') \
             NOT IN ('read committed', 'read uncommitted') THEN \
             RAISE EXCEPTION USING ERRCODE = '{WRONG_ISOLATION_SQLSTATE}', \
             MESSAGE = 'an append needs READ COMMITTED'; END IF; \
             PERFORM {take_keys}(guarded, \
             ARRAY(SELECT e->>'t' FROM jsonb_array_elements(new_events) AS t(e)), \
             ARRAY(SELECT jsonb_array_elements_text(e->'g') \
             FROM jsonb_array_elements(new_events) AS t(e))); \
             PERFORM {check}(required); \
             identified := EXISTS (SELECT 1 FROM {meta} WHERE k = 'store_id'); \
             IF NOT identified THEN RETURN; END IF; \
             IF guard IS NOT NULL THEN \
             EXECUTE guard INTO violated USING guard_values; \
             IF violated IS NOT NULL THEN RETURN; END IF; END IF; \
             drawn := {draw}(jsonb_array_length(new_events)); \
             BEGIN {insert}; \
             EXCEPTION WHEN unique_violation THEN RAISE; END; \
             last := drawn[cardinality(drawn)]; END ",
            take_keys = qualified(config, "take_keys"),
            check = qualified_check(config),
            meta = config.qualified_meta(),
            draw = qualified(config, "draw"),
        ),
    )
}

/// The locks for everything an ingest carries, then every position it could
/// need. The rows follow in statements of their own, after a `SAVEPOINT`.
fn begin_ingest(config: &NeonConfig) -> SqlStatement {
    function(
        "ingest",
        &format!(
            "{}(required integer, new_types text[], new_tags text[], wanted integer) \
             RETURNS bigint[] LANGUAGE plpgsql VOLATILE",
            qualified(config, "begin_ingest")
        ),
        &format!(
            " BEGIN PERFORM {take_keys}('{{}}', new_types, new_tags); \
             PERFORM {check}(required); \
             RETURN {draw}(wanted); END ",
            take_keys = qualified(config, "take_keys"),
            check = qualified_check(config),
            draw = qualified(config, "draw"),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::{NeonConfig, statements};

    /// Every name is qualified: there is no `search_path` on this endpoint to
    /// place a bare one with, and none in a function's body either.
    #[test]
    fn every_function_names_its_relations_in_the_configured_schema() {
        let config = NeonConfig::default()
            .with_schema("app")
            .with_event_table("log");
        for statement in statements(&config) {
            let text = &statement.query;
            assert!(
                text.starts_with("CREATE OR REPLACE FUNCTION \"app\".\"log_"),
                "{text}"
            );
            for name in [
                "\"log\"",
                "\"log_",
                "\"store_meta\"",
                "\"event_position_seq\"",
            ] {
                assert_eq!(
                    text.matches(name).count(),
                    text.matches(&format!("\"app\".{name}")).count(),
                    "{name} is bare in: {text}"
                );
            }
        }
    }

    /// A configured name holding one of the tags cannot close a body early.
    #[test]
    fn a_name_that_carries_a_tag_changes_the_tag() {
        let config = NeonConfig {
            event_table: "e$settled$keys$draw$append$ingest$".into(),
            ..NeonConfig::default()
        };
        for (statement, tag) in statements(&config).iter().zip([
            "$settled$",
            "$keys$",
            "$draw$",
            "$append$",
            "$ingest$",
        ]) {
            assert!(!statement.query.ends_with(tag), "{}", statement.query);
        }
    }

    /// The order both invariants rest on, in the one function that keeps all of
    /// it: locks, then the condition, then the draw, then the rows in a
    /// subtransaction.
    #[test]
    fn an_append_locks_then_judges_then_draws_then_writes() {
        let [.., append, _] = statements(&NeonConfig::default());
        let at = |text: &str| {
            append
                .query
                .find(text)
                .unwrap_or_else(|| panic!("{text} is missing: {}", append.query))
        };
        let steps = [
            at("event_take_keys"),
            at("EXECUTE guard"),
            at("event_draw"),
            at("BEGIN INSERT INTO"),
            at("EXCEPTION WHEN"),
        ];
        assert!(steps.is_sorted(), "{steps:?}");
    }

    /// The transaction id comes before the draw and not after it (#570): a
    /// reader between the two would see neither a writer nor a gap. Read off the
    /// text, because nothing can be made to stop between two statements of one
    /// function.
    #[test]
    fn a_draw_takes_its_transaction_id_first() {
        let [.., draw, _, _] = statements(&NeonConfig::default());
        let id = draw
            .query
            .find("PERFORM pg_current_xact_id();")
            .expect("the draw takes an id");
        let position = draw.query.find("nextval(").expect("the draw calls nextval");
        assert!(id < position, "{}", draw.query);
    }
}
