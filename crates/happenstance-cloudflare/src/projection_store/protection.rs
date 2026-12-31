//! Protection from reset: PS-18's mechanism, held in the object.
//!
//! The port supplies the refusal and leaves *what* to protect to the domain. The
//! table holds the mark the domain set, where every handle onto the object meets
//! it. `happenstance-sqlite` keeps the same table for the same reason.
//!
//! These are plain `fn`s, unlike that crate's, because nothing here waits: they
//! read like [`migrate`](CloudflareProjectionStore::migrate), which is one too.

use happenstance_core::ProjectionId;

use super::{CloudflareProjectionStore, CloudflareProjectionStoreError, key};

impl CloudflareProjectionStore {
    /// Protects `id` from [`reset`](happenstance_core::ProjectionStore::reset).
    ///
    /// Every later reset of it, through any handle onto this object, answers
    /// [`ResetError::Refused`](happenstance_core::ResetError::Refused) and runs
    /// none of its batch. Commits are not affected. Protecting a protected
    /// projection is not an error.
    ///
    /// # Errors
    ///
    /// [`CloudflareProjectionStoreError::Sql`] if the statement fails.
    pub fn protect_from_reset(
        &self,
        id: &ProjectionId,
    ) -> Result<(), CloudflareProjectionStoreError> {
        self.sql.exec(
            &format!(
                "INSERT OR IGNORE INTO {} (projection_id) VALUES (?)",
                self.tables.protection
            ),
            &[key(id)],
        )?;
        Ok(())
    }

    /// Lifts `id`'s protection. Lifting one it does not have is not an error.
    ///
    /// # Errors
    ///
    /// [`CloudflareProjectionStoreError::Sql`] if the statement fails.
    pub fn allow_reset(&self, id: &ProjectionId) -> Result<(), CloudflareProjectionStoreError> {
        self.sql.exec(
            &format!(
                "DELETE FROM {} WHERE projection_id = ?",
                self.tables.protection
            ),
            &[key(id)],
        )?;
        Ok(())
    }

    /// Whether `id` is protected from reset.
    ///
    /// # Errors
    ///
    /// [`CloudflareProjectionStoreError::Sql`] if the statement fails.
    pub fn is_protected_from_reset(
        &self,
        id: &ProjectionId,
    ) -> Result<bool, CloudflareProjectionStoreError> {
        let mut rows = self.sql.exec(
            &format!(
                "SELECT 1 FROM {} WHERE projection_id = ?",
                self.tables.protection
            ),
            &[key(id)],
        )?;
        Ok(rows.next_row().transpose()?.is_some())
    }
}
