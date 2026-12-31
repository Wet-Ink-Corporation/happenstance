//! The conformance suite's read model, behind the `conformance` feature.
//!
//! In `src/` because the orphan rule leaves it nowhere else: from `tests/`, a
//! separate crate, neither [`ProjectionProbe`] nor the store is local, so the
//! `impl` would be refused.

use happenstance_core::ProjectionProbe;

use super::{CloudflareBatch, CloudflareProjectionStore, CloudflareProjectionStoreError};
use crate::sql_storage::{SqlError, SqlValue};

impl CloudflareProjectionStore {
    /// Creates the probe table, as part of `migrate`.
    ///
    /// The value is text: the suite writes any `u64`, and a Workers SQL integer
    /// is exact only to 2^53 − 1.
    pub(super) fn create_probe_table(&self) -> Result<(), CloudflareProjectionStoreError> {
        self.sql.exec(
            &format!(
                "CREATE TABLE IF NOT EXISTS {} (\
                 k TEXT NOT NULL PRIMARY KEY, v TEXT NOT NULL) WITHOUT ROWID",
                self.tables.probe
            ),
            &[],
        )?;
        Ok(())
    }
}

impl ProjectionProbe for CloudflareProjectionStore {
    /// `false`: a batch has written nothing until it commits, so there is nothing
    /// to read through while it is open. A projection reads its own earlier writes
    /// from a step, inside the commit, which this port method cannot express. The
    /// crate's own tests hold that a step does.
    const READS_THROUGH_BATCH: bool = false;

    async fn probe_write(
        &self,
        batch: &mut CloudflareBatch,
        key: &str,
        value: u64,
    ) -> Result<(), CloudflareProjectionStoreError> {
        batch.push_raw_sql(
            format!(
                "INSERT INTO {} (k, v) VALUES (?, ?) \
                 ON CONFLICT (k) DO UPDATE SET v = excluded.v",
                self.tables.probe
            ),
            [
                SqlValue::Text(key.to_owned()),
                SqlValue::Text(value.to_string()),
            ],
        );
        Ok(())
    }

    async fn probe_delete_all(
        &self,
        batch: &mut CloudflareBatch,
    ) -> Result<(), CloudflareProjectionStoreError> {
        batch.push_raw_sql(format!("DELETE FROM {}", self.tables.probe), []);
        Ok(())
    }

    async fn probe_read(&self, key: &str) -> Result<Option<u64>, CloudflareProjectionStoreError> {
        let mut rows = self.sql.exec(
            &format!("SELECT v FROM {} WHERE k = ?", self.tables.probe),
            &[SqlValue::Text(key.to_owned())],
        )?;
        let Some(row) = rows.next_row().transpose()? else {
            return Ok(None);
        };
        match row.values() {
            [SqlValue::Text(value)] => value
                .parse()
                .map(Some)
                .map_err(CloudflareProjectionStoreError::step),
            values => Err(CloudflareProjectionStoreError::RowShape {
                expected: 1,
                actual: values.len(),
            }),
        }
    }

    /// Never called while [`READS_THROUGH_BATCH`](Self::READS_THROUGH_BATCH) is
    /// `false`. It answers with an error rather than from committed state, which
    /// PS-12 forbids.
    async fn probe_read_through(
        &self,
        _batch: &mut CloudflareBatch,
        _key: &str,
    ) -> Result<Option<u64>, CloudflareProjectionStoreError> {
        Err(SqlError::internal("a projection batch cannot be read before it commits").into())
    }
}
