//! The schema version a handle holds its database to (#579).
//!
//! Migration 5 writes a `schema_version` row beside the store's identity. A
//! schema this build does not write is refused with a typed error rather than
//! worked against until some statement meets a column it does not know.
//!
//! # Where it is read
//!
//! **On a handle's first use**, by whichever operation comes first, and never
//! again by a read: [`SchemaCheck`] remembers the answer. **Inside every append
//! and every ingest**, in the statement that reads the identity, so it costs no
//! round trip and a handle opened before a newer build migrated the database
//! stops writing at its next call.
//!
//! A child of `event_store` for the reason `identity` is one.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use happenstance_core::StoreId;
use sqlx::PgExecutor;

use super::{PostgresEventStore, identity_from_row};
use crate::error::PostgresEventStoreError;
use crate::migration::{SCHEMA_VERSION, version_from_row};

/// The version row alone, for an operation that needs no identity.
const VERSION_SQL: &str = "SELECT v FROM store_meta WHERE k = 'schema_version'";

/// The identity and the version, in one row whatever is missing: each is a
/// scalar subquery, `NULL` when its row is gone.
const IDENTITY_AND_VERSION_SQL: &str = "SELECT \
     (SELECT v FROM store_meta WHERE k = 'store_id'), \
     (SELECT v FROM store_meta WHERE k = 'schema_version')";

/// Postgres's `undefined_table`.
const UNDEFINED_TABLE: &str = "42P01";

/// Whether this handle, or a clone of it, has found the schema to be the one
/// this build writes.
///
/// Shared by clones because they share the pool, and so the database. Only a
/// success is remembered: a refused handle asks again, and works once the
/// schema has been migrated. `Relaxed`, because the flag guards no other
/// memory; the worst a stale read costs is one repeated query.
#[derive(Debug, Clone, Default)]
pub(crate) struct SchemaCheck(Arc<AtomicBool>);

impl SchemaCheck {
    /// Whether this handle, or a clone of it, has already read the version.
    fn passed(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// Reads the version through `executor`, unless this handle already has.
    ///
    /// # Errors
    ///
    /// [`SchemaNeedsMigration`](PostgresEventStoreError::SchemaNeedsMigration)
    /// or [`UnsupportedSchemaVersion`](PostgresEventStoreError::UnsupportedSchemaVersion)
    /// if the schema is not this build's, and the driver's error if the read
    /// fails.
    pub(crate) async fn once<'e, E: PgExecutor<'e>>(
        &self,
        executor: E,
    ) -> Result<(), PostgresEventStoreError> {
        if self.passed() {
            return Ok(());
        }
        let stored: Option<Vec<u8>> = sqlx::query_scalar(VERSION_SQL)
            .fetch_optional(executor)
            .await
            .map_err(unmigrated)?;
        require(stored)?;
        self.0.store(true, Ordering::Relaxed);
        Ok(())
    }
}

/// This store's identity, read with the version and only if the version is
/// this build's: what every write reads first, inside its transaction.
///
/// # Errors
///
/// As [`SchemaCheck::once`], then as [`identity_from_row`].
pub(super) async fn identity_at_this_version<'e, E: PgExecutor<'e>>(
    executor: E,
) -> Result<StoreId, PostgresEventStoreError> {
    let (identity, version): (Option<Vec<u8>>, Option<Vec<u8>>) =
        sqlx::query_as(IDENTITY_AND_VERSION_SQL)
            .fetch_one(executor)
            .await
            .map_err(unmigrated)?;
    require(version)?;
    identity_from_row(identity)
}

/// Refuses every version but this build's.
///
/// # Errors
///
/// [`SchemaNeedsMigration`](PostgresEventStoreError::SchemaNeedsMigration) for
/// an older version or none,
/// [`UnsupportedSchemaVersion`](PostgresEventStoreError::UnsupportedSchemaVersion)
/// for a newer one, and a decode error for a value that is not a version.
pub(super) fn require(stored: Option<Vec<u8>>) -> Result<(), PostgresEventStoreError> {
    let found = stored.map(|bytes| version_from_row(&bytes)).transpose()?;
    match found {
        Some(SCHEMA_VERSION) => Ok(()),
        Some(newer) if newer > SCHEMA_VERSION => {
            Err(PostgresEventStoreError::UnsupportedSchemaVersion {
                found: newer,
                supported: SCHEMA_VERSION,
            })
        }
        older => Err(PostgresEventStoreError::SchemaNeedsMigration {
            found: older,
            required: SCHEMA_VERSION,
        }),
    }
}

/// A read of `store_meta` that failed because there is no such table is a
/// schema no migration has reached, and says so.
fn unmigrated(error: sqlx::Error) -> PostgresEventStoreError {
    let undefined = error
        .as_database_error()
        .and_then(sqlx::error::DatabaseError::code)
        .is_some_and(|code| code == UNDEFINED_TABLE);
    if undefined {
        PostgresEventStoreError::SchemaNeedsMigration {
            found: None,
            required: SCHEMA_VERSION,
        }
    } else {
        PostgresEventStoreError::Driver(error)
    }
}

impl PostgresEventStore {
    /// The handle's first-use check, for an operation with no transaction of
    /// its own to make it in.
    ///
    /// # Errors
    ///
    /// As [`SchemaCheck::once`].
    pub(super) async fn require_schema(&self) -> Result<(), PostgresEventStoreError> {
        // Before the hop, so the check costs a handle in use nothing at all.
        if self.schema.passed() {
            return Ok(());
        }
        // Cheap handles, moved into the runtime hop.
        let (check, pool) = (self.schema.clone(), self.pool.clone());
        self.on_runtime(async move { check.once(&pool).await })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::{SCHEMA_VERSION, require};
    use crate::error::PostgresEventStoreError;

    fn row(version: u32) -> Vec<u8> {
        version.to_be_bytes().to_vec()
    }

    #[test]
    fn only_this_builds_version_is_accepted() {
        assert!(matches!(require(Some(row(SCHEMA_VERSION))), Ok(())));
        assert!(matches!(
            require(Some(row(SCHEMA_VERSION - 1))),
            Err(PostgresEventStoreError::SchemaNeedsMigration {
                found: Some(found),
                required: SCHEMA_VERSION,
            }) if found == SCHEMA_VERSION - 1
        ));
        assert!(matches!(
            require(None),
            Err(PostgresEventStoreError::SchemaNeedsMigration {
                found: None,
                required: SCHEMA_VERSION,
            })
        ));
        assert!(matches!(
            require(Some(row(SCHEMA_VERSION + 1))),
            Err(PostgresEventStoreError::UnsupportedSchemaVersion {
                found,
                supported: SCHEMA_VERSION,
            }) if found == SCHEMA_VERSION + 1
        ));
    }
}
