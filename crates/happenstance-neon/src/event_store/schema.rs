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
/// The version check is a function, and every statement names it or another of
/// migration 5's, so a schema from before that answers one of these, unless the
/// statement also names a column it lacks: see [`UNDEFINED_COLUMN`].
const UNDEFINED: [&str; 2] = ["42P01", "42883"];

/// `undefined_column`.
///
/// The server looks every name in a statement up before it runs any of it, the
/// check included, so none of these three codes says what version the schema
/// is. An older one has yet to gain the name and a newer one may have dropped
/// it: [`NeonEventStore::send`] asks.
const UNDEFINED_COLUMN: &str = "42703";

impl<T: SqlTransport> NeonEventStore<T> {
    /// Sends `request`, and if the answer is that a name in it does not exist,
    /// asks the schema for its version before passing that on.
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
        if !refused_with(&response, |code| {
            code == UNDEFINED_COLUMN || UNDEFINED.contains(&code)
        }) {
            return Ok(response);
        }
        let version = SqlStatement::new(format!("SELECT {}", self.at_this_version()));
        match transport
            .round_trip(SqlRequest::single(version).read_only())
            .await
        {
            // Only an answer about the version. A gateway's 503 or an expired
            // password says nothing about the schema, and would hide the error
            // the caller's own request got.
            Ok(refusal)
                if refused_with(&refusal, |code| {
                    code == VERSION_SQLSTATE || UNDEFINED.contains(&code)
                }) =>
            {
                Ok(refusal)
            }
            Ok(_) | Err(_) => Ok(response),
        }
    }
}

/// Whether the endpoint refused a request with a SQLSTATE `which` accepts.
fn refused_with(response: &HttpResponse, which: impl Fn(&str) -> bool) -> bool {
    !response.is_success()
        && serde_json::from_slice::<NeonSqlError>(&response.body)
            .is_ok_and(|sql| sql.code.as_deref().is_some_and(which))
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
    use core::cell::RefCell;
    use core::future::Future;

    use super::{NeonEventStore, SCHEMA_VERSION, UNDEFINED, sql_error};
    use crate::config::NeonConfig;
    use crate::error::{NeonError, NeonSqlError};
    use crate::transport::{HttpResponse, SqlRequest, SqlStatement, SqlTransport};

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

    /// Answers each round trip with the next of two scripted answers.
    struct Twice(RefCell<Vec<(u16, &'static str)>>);

    impl SqlTransport for Twice {
        type Error = core::convert::Infallible;

        fn round_trip(
            &self,
            _request: SqlRequest,
        ) -> impl Future<Output = Result<HttpResponse, Self::Error>> {
            let (status, body) = self.0.borrow_mut().remove(0);
            core::future::ready(Ok(HttpResponse::new(status, body)))
        }

        fn reads_settled(&self) -> impl Future<Output = ()> {
            core::future::ready(())
        }
    }

    /// What `send` passes on for a request refused with `first`, when asking
    /// for the version is answered with `second`.
    async fn passed_on(first: &'static str, second: (u16, &'static str)) -> String {
        let transport = Twice(RefCell::new(vec![(400, first), second]));
        let store = NeonEventStore::new(transport, NeonConfig::default());
        let sent = store
            .send(SqlRequest::single(SqlStatement::new("SELECT nothing")))
            .await;
        let body = sent.expect("the transport cannot fail").body;
        String::from_utf8(body.to_vec()).expect("scripted text")
    }

    const NO_COLUMN: &str = r#"{"message":"no such column","code":"42703"}"#;
    const NO_FUNCTION: &str = r#"{"message":"no such function","code":"42883"}"#;
    const NEWER: &str = r#"{"message":"refused","code":"HS001","detail":"00000005"}"#;

    /// Any missing name may be a schema of another version, and the version's
    /// own refusal says which. A function a newer schema dropped is not an old
    /// schema.
    #[tokio::test]
    async fn a_missing_name_is_answered_with_the_versions_refusal() {
        for missing in [NO_COLUMN, NO_FUNCTION] {
            assert_eq!(passed_on(missing, (400, NEWER)).await, NEWER);
        }
        assert_eq!(
            passed_on(NO_COLUMN, (400, NO_FUNCTION)).await,
            NO_FUNCTION,
            "a schema with no check is an old one"
        );
    }

    /// A version that could not be read, and one that is this build's, both
    /// leave the caller the error its own request got.
    ///
    /// Rejects passing on whatever the second request was refused with: a
    /// gateway's 503 would be retried as an outage, and the missing column
    /// never named.
    #[tokio::test]
    async fn an_answer_that_is_not_about_the_version_leaves_the_first() {
        for second in [
            (503, "upstream unavailable"),
            (400, r#"{"message":"denied","code":"28P01"}"#),
            (
                200,
                r#"{"fields":[],"rows":[{}],"command":"SELECT","rowCount":1}"#,
            ),
        ] {
            assert_eq!(passed_on(NO_COLUMN, second).await, NO_COLUMN, "{second:?}");
        }
    }

    #[test]
    fn another_sql_error_is_left_alone() {
        assert!(matches!(answered("40001", None), NeonError::Sql(_)));
    }
}
