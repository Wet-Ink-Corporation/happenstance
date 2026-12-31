//! The read model the conformance suite writes and reads back.
//!
//! It is here and not beside the tests because Rust lets a crate implement a
//! trait only if the trait or the type is its own, and to a test both are
//! somebody else's.

use happenstance_core::ProjectionProbe;
use rusqlite::OptionalExtension as _;
use rusqlite::types::Value;

use super::{BrowserBatch, BrowserProjectionStore};

pub(super) const TABLE: &str = "\
CREATE TABLE IF NOT EXISTS projection_probe (
    k TEXT    NOT NULL PRIMARY KEY,
    v INTEGER NOT NULL
) WITHOUT ROWID;";

impl ProjectionProbe for BrowserProjectionStore {
    /// A batch is a list of statements that have not run.
    const READS_THROUGH_BATCH: bool = false;

    async fn probe_write(
        &self,
        batch: &mut Self::Batch,
        key: &str,
        value: u64,
    ) -> Result<(), Self::Error> {
        batch.push(
            "INSERT INTO projection_probe (k, v) VALUES (?1, ?2) \
             ON CONFLICT (k) DO UPDATE SET v = excluded.v",
            [
                Value::Text(key.to_owned()),
                Value::Integer(value.cast_signed()),
            ],
        );
        Ok(())
    }

    async fn probe_delete_all(&self, batch: &mut Self::Batch) -> Result<(), Self::Error> {
        batch.push("DELETE FROM projection_probe", core::iter::empty());
        Ok(())
    }

    async fn probe_read(&self, key: &str) -> Result<Option<u64>, Self::Error> {
        self.with(|connection| {
            let stored: Option<i64> = connection
                .query_row("SELECT v FROM projection_probe WHERE k = ?", [key], |row| {
                    row.get(0)
                })
                .optional()?;
            Ok(stored.map(i64::cast_unsigned))
        })
    }

    /// The suite does not call this, because of the constant above.
    async fn probe_read_through(
        &self,
        _batch: &mut BrowserBatch,
        _key: &str,
    ) -> Result<Option<u64>, Self::Error> {
        Err(rusqlite::Error::InvalidQuery.into())
    }
}
