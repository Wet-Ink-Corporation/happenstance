//! Migration 5: the event log's schema version (#579), and the function every
//! statement of this adapter checks it through.
//!
//! Built here rather than read from `migrations/`, because three of its four
//! statements carry a `plpgsql` body that [`render`](super::render)'s splitter
//! would cut in half, and the fourth is worth nothing without them.

use super::{SCHEMA_VERSION, dollar_tag};
use crate::config::{NeonConfig, quote_ident, quote_literal};
use crate::transport::SqlStatement;

/// The SQLSTATE both the check and the migration's guard refuse a schema
/// version with. `DETAIL` is the stored version in hex, empty when the schema
/// records none. Postgres assigns no class `HS`; `happenstance-postgres` raises
/// the same code for the same refusal.
pub(crate) const VERSION_SQLSTATE: &str = "HS001";

/// The check function, quoted and schema-qualified: `{event_table}_schema_check`
/// in the configured schema, as the removal record's function is named.
pub(crate) fn qualified_check(config: &NeonConfig) -> String {
    format!(
        "{}.{}",
        quote_ident(&config.schema),
        quote_ident(&format!("{}_schema_check", config.event_table))
    )
}

/// Refuses a schema a newer build has migrated, before anything else in the
/// batch runs. Without it the older build's `CREATE OR REPLACE FUNCTION`s would
/// put its own bodies back under a version number that promises newer ones.
///
/// `to_regclass`, because the first batch a schema ever sees finds no table.
///
/// It first takes the lock `happenstance-postgres`'s guard takes, held until
/// the batch ends. Every process may send the batch at its start, and two at
/// once would take the same tables' locks in an order that can deadlock.
pub(super) fn guard_statement(config: &NeonConfig) -> SqlStatement {
    let meta = config.qualified_meta();
    block(
        "guard",
        &format!(
            " DECLARE stored bytea; BEGIN \
             PERFORM pg_advisory_xact_lock(hashtextextended('happenstance:migrate', 0)); \
             IF to_regclass({meta_literal}) IS NOT NULL THEN \
             SELECT v INTO stored FROM {meta} WHERE k = 'schema_version'; \
             IF stored > int4send({SCHEMA_VERSION}) THEN \
             RAISE EXCEPTION USING ERRCODE = '{VERSION_SQLSTATE}', \
             MESSAGE = 'the event log was migrated by a newer build', \
             DETAIL = encode(stored, 'hex'); \
             END IF; END IF; END ",
            meta_literal = quote_literal(&meta),
        ),
    )
}

/// Migration 5's three statements, in order:
///
/// 1. `xact_id` loses its default. No `INSERT` a build before `0.9.0` sends
///    names that column, so each then fails its `NOT NULL` whole. Conditional,
///    because `ALTER TABLE` takes an exclusive lock whether or not there is a
///    default to drop.
/// 2. The check function: true at the version asked for, and
///    [`VERSION_SQLSTATE`] at any other or none. `STABLE` and without a row's
///    columns in its argument, so the planner makes it a filter evaluated once
///    ahead of the scan, on an empty table too.
/// 3. The version row, raised and never lowered.
pub(super) fn statements(config: &NeonConfig) -> [SqlStatement; 3] {
    let event = config.qualified_event();
    let meta = config.qualified_meta();
    let default = block(
        "default",
        &format!(
            " BEGIN IF EXISTS (SELECT 1 FROM pg_attribute \
             WHERE attrelid = {event_literal}::regclass \
             AND attname = 'xact_id' AND atthasdef) THEN \
             ALTER TABLE {event} ALTER COLUMN xact_id DROP DEFAULT; \
             END IF; END ",
            event_literal = quote_literal(&event),
        ),
    );

    let head = format!(
        "CREATE OR REPLACE FUNCTION {check}(required integer) RETURNS boolean \
         LANGUAGE plpgsql STABLE PARALLEL SAFE SET search_path = pg_catalog, pg_temp AS ",
        check = qualified_check(config),
    );
    let body = format!(
        " DECLARE stored bytea; BEGIN \
         SELECT v INTO stored FROM {meta} WHERE k = 'schema_version'; \
         IF stored = int4send(required) THEN RETURN true; END IF; \
         RAISE EXCEPTION USING ERRCODE = '{VERSION_SQLSTATE}', \
         MESSAGE = 'the event log is not at the schema version this build requires', \
         DETAIL = coalesce(encode(stored, 'hex'), ''); END "
    );
    let tag = dollar_tag("check", &[&head, &body]);

    [
        default,
        SqlStatement::new(format!("{head}{tag}{body}{tag}")),
        SqlStatement::new(format!(
            "INSERT INTO {meta} AS m (k, v) \
             VALUES ('schema_version', int4send({SCHEMA_VERSION})) \
             ON CONFLICT (k) DO UPDATE SET v = EXCLUDED.v WHERE m.v < EXCLUDED.v"
        )),
    ]
}

/// `body` as a `DO` block whose tag no configured name in it can close.
fn block(tag: &str, body: &str) -> SqlStatement {
    let tag = dollar_tag(tag, &[body]);
    SqlStatement::new(format!("DO {tag}{body}{tag}"))
}

#[cfg(test)]
mod tests {
    use super::{NeonConfig, VERSION_SQLSTATE, guard_statement, qualified_check, statements};
    use crate::migration::SCHEMA_VERSION;

    fn config() -> NeonConfig {
        NeonConfig::default().with_schema("app")
    }

    /// The version in the SQL is this build's, in the two statements that
    /// carry it, and the row is only ever raised.
    #[test]
    fn the_statements_carry_this_builds_version() {
        let version = format!("int4send({SCHEMA_VERSION})");
        let [_, check, row] = statements(&config());

        assert!(guard_statement(&config()).query.contains(&version));
        assert!(row.query.contains(&version), "{}", row.query);
        assert!(
            row.query.ends_with("WHERE m.v < EXCLUDED.v"),
            "{}",
            row.query
        );
        // The check takes the version as an argument, so that a build never
        // depends on which build's migration created the function last.
        assert!(!check.query.contains(&version), "{}", check.query);
    }

    /// Every name is qualified: there is no `search_path` on this endpoint to
    /// place a bare one with.
    #[test]
    fn every_statement_names_its_relations_in_the_configured_schema() {
        assert_eq!(qualified_check(&config()), "\"app\".\"event_schema_check\"");
        let [default, check, row] = statements(&config());
        assert!(default.query.contains("ALTER TABLE \"app\".\"event\" "));
        assert!(check.query.contains("FROM \"app\".\"store_meta\" "));
        assert!(row.query.starts_with("INSERT INTO \"app\".\"store_meta\" "));
        assert!(
            guard_statement(&config())
                .query
                .contains("to_regclass('\"app\".\"store_meta\"')")
        );
    }

    /// A configured name holding one of the tags cannot close a body early.
    #[test]
    fn a_name_that_carries_a_tag_changes_the_tag() {
        let hostile = NeonConfig {
            event_table: "e$check$x$default$".into(),
            meta_table: "m$guard$".into(),
            ..config()
        };
        let [default, check, _] = statements(&hostile);

        for (statement, tag) in [
            (guard_statement(&hostile), "$guard$"),
            (default, "$default$"),
            (check, "$check$"),
        ] {
            assert!(
                !statement.query.ends_with(tag),
                "{tag} would close early: {}",
                statement.query
            );
        }
    }

    #[test]
    fn the_refusal_code_is_the_one_the_postgres_adapter_raises() {
        assert_eq!(VERSION_SQLSTATE, "HS001");
    }
}
