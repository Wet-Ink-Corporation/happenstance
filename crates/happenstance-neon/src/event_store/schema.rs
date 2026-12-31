//! The schema version every statement of this store requires (#579).
//!
//! Migration 5 writes a `schema_version` row beside the store's identity, and a
//! function that compares it. A schema this build does not write is refused
//! with a typed error, rather than worked against until some statement meets a
//! column it does not know.
//!
//! # Checked in every statement, not on a handle's first use
//!
//! `happenstance-postgres` remembers its first successful check. This store
//! does not, because a Workers deployment builds a handle per request: a
//! remembered check would be a second round trip on every request, where a
//! filter inside the statement being sent anyway is none. It also means a
//! handle opened before a newer build migrated the database stops at its next
//! call, reads included.
//!
//! A child of `event_store` so the lines of `event_store.rs` that the
//! specification and the decisions cite stay where they are.

use super::NeonEventStore;
use crate::error::{NeonError, NeonSqlError};
use crate::migration::{SCHEMA_VERSION, VERSION_SQLSTATE, qualified_check};

/// What Postgres answers when a statement names something no migration has
/// created: `undefined_table`, `undefined_column` and `undefined_function`.
///
/// Every name this adapter sends is one a migration creates or the server
/// ships, so each means a schema older than this build. The function is the one
/// a `0.8` schema is missing.
const UNDEFINED: [&str; 3] = ["42P01", "42703", "42883"];

impl<T> NeonEventStore<T> {
    /// A condition that is true at this build's schema version and raises at
    /// any other, for a statement's `WHERE`.
    ///
    /// It names no column of the row being filtered, so the planner evaluates
    /// it once ahead of the scan, on an empty table too. Put it in an `AND`,
    /// never behind an `OR` or beside a condition that could decide the answer
    /// without it.
    pub(super) fn at_this_version(&self) -> String {
        format!("{}({SCHEMA_VERSION})", qualified_check(self.config()))
    }
}

/// A SQL error as this store reports it: the schema's refusal by name, and
/// everything else as it came.
pub(super) fn sql_error<E>(sql: NeonSqlError) -> NeonError<E> {
    match sql.code.as_deref() {
        Some(VERSION_SQLSTATE) => match refused_version(sql.detail.as_deref()) {
            Ok(Some(found)) if found > SCHEMA_VERSION => NeonError::UnsupportedSchemaVersion {
                found,
                supported: SCHEMA_VERSION,
            },
            Ok(found) => NeonError::SchemaNeedsMigration {
                found,
                required: SCHEMA_VERSION,
            },
            Err(NotAVersion) => NeonError::Sql(sql),
        },
        Some(code) if UNDEFINED.contains(&code) => NeonError::SchemaNeedsMigration {
            found: None,
            required: SCHEMA_VERSION,
        },
        _ => NeonError::Sql(sql),
    }
}

/// A refusal's `DETAIL` that is not a version. The caller leaves the SQL error
/// as it came rather than guess.
struct NotAVersion;

/// The version a refusal's `DETAIL` carries, or `None` for a schema that
/// records none.
///
/// # Errors
///
/// [`NotAVersion`] for anything but four bytes in hex.
fn refused_version(detail: Option<&str>) -> Result<Option<u32>, NotAVersion> {
    match detail {
        None | Some("") => Ok(None),
        Some(hex) if hex.len() == 8 => u32::from_str_radix(hex, 16)
            .map(Some)
            .map_err(|_| NotAVersion),
        Some(_) => Err(NotAVersion),
    }
}

#[cfg(test)]
mod tests {
    use super::{SCHEMA_VERSION, UNDEFINED, sql_error};
    use crate::error::{NeonError, NeonSqlError};

    fn answered(code: &str, detail: Option<&str>) -> NeonError<core::convert::Infallible> {
        sql_error(NeonSqlError {
            message: "refused".to_owned(),
            code: Some(code.to_owned()),
            detail: detail.map(str::to_owned),
            hint: None,
            severity: None,
        })
    }

    #[test]
    fn a_newer_version_is_unsupported() {
        let detail = format!("{:08x}", SCHEMA_VERSION + 1);
        assert!(matches!(
            answered("HS001", Some(&detail)),
            NeonError::UnsupportedSchemaVersion { found, supported: SCHEMA_VERSION }
                if found == SCHEMA_VERSION + 1
        ));
    }

    #[test]
    fn an_older_version_or_none_needs_migration() {
        let detail = format!("{:08x}", SCHEMA_VERSION - 1);
        assert!(matches!(
            answered("HS001", Some(&detail)),
            NeonError::SchemaNeedsMigration { found: Some(found), required: SCHEMA_VERSION }
                if found == SCHEMA_VERSION - 1
        ));
        for unrecorded in [
            answered("HS001", Some("")),
            answered("HS001", None),
            answered(UNDEFINED[0], None),
            answered(UNDEFINED[1], None),
            answered(UNDEFINED[2], None),
        ] {
            assert!(
                matches!(
                    unrecorded,
                    NeonError::SchemaNeedsMigration { found: None, .. }
                ),
                "{unrecorded:?}"
            );
        }
    }

    /// A stored value that is not four bytes is not a version, so it is
    /// reported as the refusal it was and never as a number.
    #[test]
    fn a_detail_that_is_not_a_version_stays_a_sql_error() {
        for detail in ["04", "zzzzzzzz", "0000000004"] {
            assert!(
                matches!(answered("HS001", Some(detail)), NeonError::Sql(_)),
                "{detail}"
            );
        }
    }

    #[test]
    fn another_sql_error_is_left_alone() {
        assert!(matches!(answered("40001", None), NeonError::Sql(_)));
    }
}
