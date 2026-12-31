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
use crate::transport::{HttpResponse, SqlRequest, SqlStatement, SqlTransport};

/// What Postgres answers when a statement names a table or a function no
/// migration has created: `undefined_table` and `undefined_function`.
///
/// The version check is a function, and every statement names it, so a schema
/// from before migration 5 answers one of these, unless the statement also
/// names a column it lacks: see [`UNDEFINED_COLUMN`].
const UNDEFINED: [&str; 2] = ["42P01", "42883"];

/// `undefined_column`, which the server answers before it looks up the check,
/// so it says nothing about the version. An older schema has yet to gain the
/// column and a newer one may have dropped it: [`NeonEventStore::send`] asks.
const UNDEFINED_COLUMN: &str = "42703";

impl<T: SqlTransport> NeonEventStore<T> {
    /// Sends `request`, and if the answer is that a column does not exist, asks
    /// the schema for its version before passing that on.
    ///
    /// The answer returned is then the version's refusal, or the one the
    /// request got if the version is this build's or could not be read. The
    /// second round trip is made on that failure only.
    ///
    /// # Errors
    ///
    /// [`NeonError::Transport`] if `request` got no answer.
    pub(super) async fn send(
        &self,
        request: SqlRequest,
    ) -> Result<HttpResponse, NeonError<T::Error>> {
        let transport = self.transport();
        let response = transport
            .round_trip(request)
            .await
            .map_err(NeonError::Transport)?;
        if !lacks_a_column(&response) {
            return Ok(response);
        }
        let version = SqlStatement::new(format!("SELECT {}", self.at_this_version()));
        match transport
            .round_trip(SqlRequest::single(version).read_only())
            .await
        {
            Ok(refusal) if !refusal.is_success() => Ok(refusal),
            Ok(_) | Err(_) => Ok(response),
        }
    }
}

/// Whether the endpoint refused a statement for a column that does not exist.
fn lacks_a_column(response: &HttpResponse) -> bool {
    !response.is_success()
        && serde_json::from_slice::<NeonSqlError>(&response.body)
            .is_ok_and(|sql| sql.code.as_deref() == Some(UNDEFINED_COLUMN))
}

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

    /// A missing column says nothing about the version, because the server
    /// answers it before the check runs: a newer schema may have dropped it.
    /// `send` asks for the version before this is reached.
    #[test]
    fn a_missing_column_stays_the_sql_error_it_is() {
        assert!(matches!(answered("42703", None), NeonError::Sql(_)));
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
