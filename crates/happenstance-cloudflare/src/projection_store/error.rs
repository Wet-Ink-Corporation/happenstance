//! How the projection store fails.

use std::error::Error;

use happenstance_core::SequencePosition;

use crate::sql_storage::{SqlError, SqlValue};

/// How [`CloudflareProjectionStore`](super::CloudflareProjectionStore) fails.
///
/// `!Send`, as [`CloudflareEventStoreError`](crate::CloudflareEventStoreError)
/// is and for its reason: [`Sql`](Self::Sql) keeps the live value the runtime
/// threw.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CloudflareProjectionStoreError {
    /// The Workers SQL API failed, or the transaction did not commit.
    #[error(transparent)]
    Sql(#[from] SqlError),

    /// A statement or a closure the batch queued failed, and nothing of the batch
    /// was kept.
    ///
    /// `source` is [`Sql`](Self::Sql) when the runtime refused a statement, and
    /// [`Step`](Self::Step) when a closure refused for a reason of its own.
    #[error("step {index} of the projection batch failed")]
    AtStep {
        /// Which one, counting from zero in the order they were queued.
        index: usize,
        /// Why. Boxed because the type would otherwise contain itself.
        source: Box<Self>,
    },

    /// A closure queued with
    /// [`push_step`](super::CloudflareBatch::push_step) refused for a reason of its
    /// own. Built by [`step`](Self::step), and reported inside
    /// [`AtStep`](Self::AtStep).
    ///
    /// The one type-erased error here. It is the application's error, not this
    /// adapter's, and the port's associated `Error` type leaves nowhere to name
    /// it.
    #[error("the step refused")]
    Step(#[source] Box<dyn Error>),

    /// The checkpoint row came back with the wrong number of columns.
    #[error("the checkpoint row had {actual} columns, expected {expected}")]
    RowShape {
        /// Columns the `SELECT` asked for.
        expected: usize,
        /// Columns the row carried.
        actual: usize,
    },

    /// The stored checkpoint position is not a [`SequencePosition`] Workers SQL
    /// can carry: not an integer, below one, or past 2^53 − 1.
    #[error("the stored checkpoint position {stored:?} is not a usable sequence position")]
    StoredPosition {
        /// What the row held.
        stored: SqlValue,
    },

    /// The stored checkpoint authority is not one this build knows.
    ///
    /// Reported rather than read as authoritative, which would vouch for rows
    /// whose state this build cannot name.
    #[error("the stored checkpoint authority {stored:?} is not one this build recognises")]
    InvalidAuthority {
        /// What the row held.
        stored: SqlValue,
    },

    /// A commit's position is past 2^53 − 1, the largest integer a Workers SQL
    /// binding carries exactly. Refused before any statement.
    #[error("position {position} is past the largest a Workers SQL binding carries exactly")]
    PositionOutOfRange {
        /// The position the commit asked for.
        position: SequencePosition,
    },

    /// A batch another store began reached
    /// [`rollback`](happenstance_core::ProjectionStore::rollback). `commit` and
    /// `reset` report the same mistake through the port's own variants.
    #[error("the batch was begun on a different store")]
    ForeignBatch,
}

impl CloudflareProjectionStoreError {
    /// A step's own failure, for a closure handed to
    /// [`push_step`](super::CloudflareBatch::push_step).
    ///
    /// The commit reports it as [`AtStep`](Self::AtStep), whose `source` is the
    /// value this returns. A caller that knows the type of `error` gets it back
    /// from there with `downcast_ref`.
    ///
    /// ```
    /// use happenstance_cloudflare::projection_store::{
    ///     CloudflareBatch, CloudflareProjectionStoreError,
    /// };
    ///
    /// #[derive(Debug)]
    /// struct Overdrawn;
    ///
    /// impl std::fmt::Display for Overdrawn {
    ///     fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    ///         f.write_str("the balance went negative")
    ///     }
    /// }
    ///
    /// impl std::error::Error for Overdrawn {}
    ///
    /// fn refuse(batch: &mut CloudflareBatch) {
    ///     batch.push_step(|_sql| Err(CloudflareProjectionStoreError::step(Overdrawn)));
    /// }
    /// ```
    pub fn step(error: impl Error + 'static) -> Self {
        Self::Step(Box::new(error))
    }
}
