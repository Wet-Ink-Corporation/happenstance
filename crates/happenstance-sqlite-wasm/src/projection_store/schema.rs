//! The checkpoint tables, and how a file gets them.
//!
//! They are `happenstance-sqlite`'s, as the event store's are, and
//! `tests/same_file_format.rs` compares these texts too. They keep a version of
//! their own, because a file may hold a log, read models or both.

use happenstance_core::ProjectionId;
use rusqlite::{Connection, TransactionBehavior};

use crate::error::BrowserProjectionStoreError;

/// The latest version this build reads.
const VERSION: u32 = 2;

/// The version of a file in which no projection was ever protected.
const BASELINE: u32 = 1;

const VERSION_KEY: &str = "schema_version";

/// How far each projection has got, and the file's version.
const CHECKPOINTS: &str = "\
CREATE TABLE IF NOT EXISTS projection_checkpoint (
    projection_id TEXT    NOT NULL PRIMARY KEY,
    position      INTEGER NOT NULL,
    authority     TEXT    NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS projection_meta (
    k TEXT    NOT NULL PRIMARY KEY,
    v INTEGER NOT NULL
) WITHOUT ROWID;";

/// The projections that may not be reset.
const PROTECTIONS: &str = "\
CREATE TABLE IF NOT EXISTS projection_protection (
    projection_id TEXT NOT NULL PRIMARY KEY
) WITHOUT ROWID;";

/// Gives a file the tables it does not have yet.
///
/// # Errors
///
/// SQLite failed, or the file is at a version this build does not read.
pub(super) fn prepare(connection: &mut Connection) -> Result<(), BrowserProjectionStoreError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    transaction.execute_batch(CHECKPOINTS)?;
    transaction.execute_batch(PROTECTIONS)?;
    #[cfg(feature = "conformance")]
    transaction.execute_batch(super::probe::TABLE)?;
    transaction.execute(
        "INSERT OR IGNORE INTO projection_meta (k, v) VALUES (?, ?)",
        rusqlite::params![VERSION_KEY, BASELINE],
    )?;
    let found: u32 = transaction.query_row(
        "SELECT v FROM projection_meta WHERE k = ?",
        [VERSION_KEY],
        |row| row.get(0),
    )?;
    if found > VERSION {
        return Err(BrowserProjectionStoreError::UnsupportedSchemaVersion {
            found,
            supported: VERSION,
        });
    }
    transaction.commit()?;
    Ok(())
}

/// Protects a projection, and raises the file's version to the one that knows
/// what a protection is. An older build then refuses the file, where it would
/// otherwise reset the projection.
///
/// # Errors
///
/// SQLite failed.
pub(super) fn protect(connection: &mut Connection, id: &ProjectionId) -> rusqlite::Result<()> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    transaction.execute(
        "INSERT OR IGNORE INTO projection_protection (projection_id) VALUES (?)",
        [id.as_str()],
    )?;
    transaction.execute(
        "UPDATE projection_meta SET v = ?1 WHERE k = ?2 AND v < ?1",
        rusqlite::params![VERSION, VERSION_KEY],
    )?;
    transaction.commit()
}

/// Whether a projection is protected.
///
/// # Errors
///
/// SQLite failed.
pub(super) fn is_protected(connection: &Connection, id: &ProjectionId) -> rusqlite::Result<bool> {
    connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM projection_protection WHERE projection_id = ?)",
        [id.as_str()],
        |row| row.get(0),
    )
}

#[cfg(test)]
mod tests {
    use happenstance_core::ProjectionId;
    use rusqlite::Connection;

    use super::{CHECKPOINTS, VERSION, is_protected, prepare, protect};
    use crate::error::BrowserProjectionStoreError;

    fn version(connection: &Connection) -> u32 {
        connection
            .query_row("SELECT v FROM projection_meta", [], |row| row.get(0))
            .expect("a prepared file has a version")
    }

    /// Rejects a file marked as one an older build must refuse before it has
    /// anything that build would get wrong, and one never marked at all.
    #[test]
    fn the_version_rises_with_the_first_protection() {
        let mut connection = Connection::open_in_memory().expect("SQLite opens in memory");
        prepare(&mut connection).expect("an empty file gets its tables");
        assert_eq!(version(&connection), 1);

        protect(&mut connection, &ProjectionId::from_static("ledger")).expect("it is protected");
        prepare(&mut connection).expect("the file opens again");

        assert_eq!(version(&connection), 2);
    }

    /// Rejects a `prepare` that gives the protections their table in a new file
    /// only. An older `happenstance-sqlite` wrote files without it.
    #[test]
    fn a_file_from_before_protections_opens() {
        let mut connection = Connection::open_in_memory().expect("SQLite opens in memory");
        connection
            .execute_batch(CHECKPOINTS)
            .and_then(|()| {
                connection.execute(
                    "INSERT INTO projection_meta VALUES ('schema_version', 1)",
                    [],
                )
            })
            .expect("the older file is written");

        prepare(&mut connection).expect("it opens");

        let ledger = ProjectionId::from_static("ledger");
        assert!(!is_protected(&connection, &ledger).expect("it reads"));
        assert_eq!(version(&connection), 1);
    }

    /// Rejects a `prepare` that reads a file it does not understand.
    #[test]
    fn a_newer_file_is_refused_and_left_alone() {
        let mut connection = Connection::open_in_memory().expect("SQLite opens in memory");
        prepare(&mut connection).expect("an empty file gets its tables");
        connection
            .execute("UPDATE projection_meta SET v = 9", [])
            .expect("the version is set");

        assert!(matches!(
            prepare(&mut connection),
            Err(BrowserProjectionStoreError::UnsupportedSchemaVersion {
                found: 9,
                supported: VERSION
            })
        ));
        assert_eq!(version(&connection), 9);
    }
}
