//! The tables, and how a file gets them.
//!
//! The file format is `happenstance-sqlite`'s, version for version: the three
//! scripts below are that crate's three migrations, copied. So a log exported
//! from a browser opens in the host adapter, and the write groups and removal
//! records that sync needs are in the file from its first event.
//! `tests/same_file_format.rs` fails if the two texts part.

use happenstance_core::StoreId;
use rusqlite::{Connection, OptionalExtension as _, TransactionBehavior};

use crate::error::BrowserEventStoreError;
use crate::row;

/// The version a file is at once the three scripts have run.
pub(crate) const VERSION: u32 = 3;

const VERSION_KEY: &str = "schema_version";
const STORE_ID_KEY: &str = "store_id";

/// The log, its two indexes and the file's own facts.
const EVENTS: &str = "\
CREATE TABLE IF NOT EXISTS event (
    position        INTEGER PRIMARY KEY AUTOINCREMENT,
    event_type      TEXT    NOT NULL,
    data            BLOB    NOT NULL,
    metadata        BLOB,
    tags            BLOB    NOT NULL,
    origin_store    BLOB,
    origin_position INTEGER,
    recorded_at     INTEGER NOT NULL,
    UNIQUE (origin_store, origin_position)
);
CREATE INDEX IF NOT EXISTS event_type_idx ON event(event_type, position);
CREATE TABLE IF NOT EXISTS event_tag (
    tag        TEXT    NOT NULL,
    position   INTEGER NOT NULL REFERENCES event(position),
    event_type TEXT    NOT NULL,
    PRIMARY KEY (tag, position)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS tag_cardinality (
    tag    TEXT    PRIMARY KEY,
    events INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS store_meta (
    k TEXT PRIMARY KEY,
    v BLOB NOT NULL
) WITHOUT ROWID;";

/// Which events one append wrote together.
const WRITE_GROUPS: &str = "\
ALTER TABLE event ADD COLUMN write_group INTEGER;
ALTER TABLE event ADD COLUMN group_guard BLOB;";

/// Which events were removed, so that a sync never brings one back.
const REMOVALS: &str = "\
CREATE TABLE IF NOT EXISTS event_removed (
    origin_store    BLOB    NOT NULL,
    origin_position INTEGER NOT NULL,
    PRIMARY KEY (origin_store, origin_position)
) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS event_record_removal AFTER DELETE ON event
WHEN OLD.origin_store IS NOT NULL
BEGIN
    INSERT INTO event_removed (origin_store, origin_position)
    VALUES (OLD.origin_store, OLD.origin_position)
    ON CONFLICT (origin_store, origin_position) DO NOTHING;
END;";

/// Sets what both stores need of a connection.
///
/// # Errors
///
/// SQLite failed.
pub(crate) fn configure(connection: &Connection) -> rusqlite::Result<()> {
    connection.pragma_update(None, "foreign_keys", true)?;
    // Every commit reaches the storage before the caller hears of it. A synced
    // log has to be written this way (SY-33): a peer that has seen an event must
    // never find its position given to another.
    connection.pragma_update(None, "synchronous", "FULL")
}

/// Gives an empty file its tables and its identity, and reads the identity of
/// one that has them.
///
/// One transaction, so a tab closed halfway through leaves an empty file.
///
/// # Errors
///
/// SQLite failed, or the file is at a version this build does not read.
pub(crate) fn prepare(connection: &mut Connection) -> Result<StoreId, BrowserEventStoreError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let created: bool = transaction.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'store_meta')",
        [],
        |row| row.get(0),
    )?;
    if !created {
        for script in [EVENTS, WRITE_GROUPS, REMOVALS] {
            transaction.execute_batch(script)?;
        }
        transaction.execute(
            "INSERT INTO store_meta (k, v) VALUES (?, ?), (?, randomblob(16))",
            rusqlite::params![VERSION_KEY, VERSION, STORE_ID_KEY],
        )?;
    }

    let found: Option<u32> = transaction
        .query_row(
            "SELECT CAST(v AS INTEGER) FROM store_meta WHERE k = ?",
            [VERSION_KEY],
            |row| row.get(0),
        )
        .optional()?;
    let found = found.unwrap_or(0);
    if found != VERSION {
        return Err(BrowserEventStoreError::UnsupportedSchemaVersion {
            found,
            supported: VERSION,
        });
    }
    let store_id: Vec<u8> = transaction
        .query_row(
            "SELECT CAST(v AS BLOB) FROM store_meta WHERE k = ?",
            [STORE_ID_KEY],
            |row| row.get(0),
        )
        .optional()?
        .ok_or(BrowserEventStoreError::MissingIdentity)?;
    let store_id = row::store_id(&store_id)?;
    transaction.commit()?;
    Ok(store_id)
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::{VERSION, prepare};
    use crate::error::BrowserEventStoreError;

    /// Rejects a `prepare` that mints an identity whenever it runs: every
    /// reload of the page would then rename the log.
    #[test]
    fn a_second_opening_keeps_the_identity() {
        let mut connection = Connection::open_in_memory().expect("SQLite opens in memory");

        let first = prepare(&mut connection).expect("an empty file gets its tables");
        let second = prepare(&mut connection).expect("a prepared file opens again");

        assert_eq!(first, second);
    }

    /// Rejects a `prepare` that reads a file it does not understand, or
    /// rewrites its version.
    #[test]
    fn a_newer_file_is_refused_and_left_alone() {
        let mut connection = Connection::open_in_memory().expect("SQLite opens in memory");
        prepare(&mut connection).expect("an empty file gets its tables");
        connection
            .execute("UPDATE store_meta SET v = 9 WHERE k = 'schema_version'", [])
            .expect("the version is set");

        for _ in 0..2 {
            assert!(matches!(
                prepare(&mut connection),
                Err(BrowserEventStoreError::UnsupportedSchemaVersion {
                    found: 9,
                    supported: VERSION
                })
            ));
        }
    }
}
