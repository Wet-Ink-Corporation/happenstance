//! The projection store: read models, and how far each one has got.
//!
//! # One transaction
//!
//! A commit writes the read model's rows and the projection's checkpoint in one
//! transaction, inside one call to `poll`. So a tab closed at any moment leaves
//! both or neither, and the projection carries on from where its rows are.
//!
//! As with the event store's `append`, there is no `.await` in `commit` or
//! `reset`. A future polled once has finished, and one never polled has written
//! nothing.
//!
//! # In the log's file, or in one of its own
//!
//! Either works. This store has its own connection and its own tables, so it
//! opens on a file that holds a log and on one that does not. A shared one takes
//! up one of the storage's places instead of two.
//!
//! `OriginStorage` cannot delete a file, so a read model is built again in the
//! one it is in: [`reset`](ProjectionStore::reset) it and run the projection from
//! the start.
//!
//! # The read model's own tables
//!
//! The application creates them and reads them, through
//! [`with_connection`](BrowserProjectionStore::with_connection). It lends out the
//! store's own connection for one call. **The browser's storage has no locks
//! between connections**, so a transaction open on a second one would not keep
//! this store from running in the middle of it.

use std::cell::RefCell;
use std::rc::Rc;

use happenstance_core::{
    Authority, Checkpoint, CommitError, ProjectionId, ProjectionStore, ResetError, SequencePosition,
};
use rusqlite::{Connection, OptionalExtension as _, TransactionBehavior};

use crate::error::BrowserProjectionStoreError;
use crate::row;
use crate::turn::Turn;

mod batch;
#[cfg(feature = "conformance")]
mod probe;
mod schema;

pub use batch::BrowserBatch;

/// The two words the `authority` column holds.
const LIVE: &str = "live";
const REBUILDING: &str = "rebuilding";

/// One projection store over one SQLite connection.
///
/// **A clone is another handle onto the same store**, and either accepts a
/// batch the other began. Clones share the connection through an [`Rc`], so none
/// of them can leave the thread. The [`RefCell`] is there because the port takes
/// `&self` and a transaction needs `&mut`, and no borrow is held between two
/// calls to `poll`.
#[derive(Debug, Clone)]
pub struct BrowserProjectionStore {
    connection: Rc<RefCell<Connection>>,
}

impl BrowserProjectionStore {
    /// Opens a store over a connection, creating its tables if the file has
    /// none.
    ///
    /// For read models that survive a reload, open it through `OriginStorage`
    /// instead, which exists on `wasm32` only.
    ///
    /// # Errors
    ///
    /// SQLite failed, the file is at a version this build does not read, or
    /// another store was at work
    /// ([`Reentered`](BrowserProjectionStoreError::Reentered)).
    pub fn new(connection: Connection) -> Result<Self, BrowserProjectionStoreError> {
        Self::open(|| Ok(connection))
    }

    /// As [`new`](Self::new), making the connection only once it is this store's
    /// turn. To make one creates the file, and a refused call must not.
    pub(crate) fn open(
        connect: impl FnOnce() -> rusqlite::Result<Connection>,
    ) -> Result<Self, BrowserProjectionStoreError> {
        let _held = Turn::take().ok_or(BrowserProjectionStoreError::Reentered)?;
        let mut connection = connect()?;
        crate::schema::configure(&connection)?;
        schema::prepare(&mut connection)?;
        Ok(Self {
            connection: Rc::new(RefCell::new(connection)),
        })
    }

    /// Runs the application's own SQL on this file: to create the tables a read
    /// model needs, and to query them.
    ///
    /// Rows a projection writes belong in its [`BrowserBatch`] instead, which
    /// lands in one transaction with the checkpoint.
    ///
    /// ```
    /// # use happenstance_sqlite_wasm::{BrowserProjectionStore, BrowserProjectionStoreError};
    /// # use happenstance_sqlite_wasm::rusqlite::Connection;
    /// # fn main() -> Result<(), BrowserProjectionStoreError> {
    /// # let models = BrowserProjectionStore::new(Connection::open_in_memory()?)?;
    /// models.with_connection(|connection| {
    ///     connection.execute_batch("CREATE TABLE IF NOT EXISTS seat (name TEXT PRIMARY KEY)")
    /// })?;
    /// let seats: i64 = models.with_connection(|connection| {
    ///     connection.query_row("SELECT count(*) FROM seat", [], |row| row.get(0))
    /// })?;
    /// # assert_eq!(seats, 0);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// It is lent by shared reference, so that nothing can put another
    /// connection in its place. For a transaction, use
    /// [`unchecked_transaction`](Connection::unchecked_transaction), and end it
    /// in `work`. Every other store in the worker refuses every call made from
    /// inside `work`.
    ///
    /// A setting changed with a `PRAGMA` stays changed for the store. Do not
    /// `ATTACH` a file that another store has open, because that is a second
    /// connection onto it.
    ///
    /// # Errors
    ///
    /// `work` failed, or it returned with a transaction still open. That
    /// transaction is undone, and unless `work` had an error of its own to
    /// report this returns
    /// [`TransactionLeftOpen`](BrowserProjectionStoreError::TransactionLeftOpen).
    /// Called from inside `work`, it returns
    /// [`Reentered`](BrowserProjectionStoreError::Reentered).
    pub fn with_connection<T>(
        &self,
        work: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, BrowserProjectionStoreError> {
        self.with(|connection| {
            let result = work(connection);
            if connection.is_autocommit() {
                return Ok(result?);
            }
            let undone = connection.execute_batch("ROLLBACK");
            result?;
            undone?;
            Err(BrowserProjectionStoreError::TransactionLeftOpen)
        })
    }

    /// Refuses every later [`reset`](ProjectionStore::reset) of a projection
    /// with [`ResetError::Refused`], through any handle onto this file.
    ///
    /// For a read model that cannot be built again, such as one whose log has
    /// been cut short. The projection still commits. Protecting it a second time
    /// changes nothing.
    ///
    /// # Errors
    ///
    /// SQLite failed.
    pub fn protect_from_reset(&self, id: &ProjectionId) -> Result<(), BrowserProjectionStoreError> {
        self.with(|connection| Ok(schema::protect(connection, id)?))
    }

    /// Lets a projection be reset again. One that was not protected stays as it
    /// was.
    ///
    /// # Errors
    ///
    /// SQLite failed.
    pub fn allow_reset(&self, id: &ProjectionId) -> Result<(), BrowserProjectionStoreError> {
        self.with(|connection| {
            connection.execute(
                "DELETE FROM projection_protection WHERE projection_id = ?",
                [id.as_str()],
            )?;
            Ok(())
        })
    }

    /// Whether a projection is protected from reset.
    ///
    /// # Errors
    ///
    /// SQLite failed.
    pub fn is_protected_from_reset(
        &self,
        id: &ProjectionId,
    ) -> Result<bool, BrowserProjectionStoreError> {
        self.with(|connection| Ok(schema::is_protected(connection, id)?))
    }

    /// Whether this store, or a clone of it, began the batch.
    fn began(&self, batch: &BrowserBatch) -> bool {
        batch.began_on.ptr_eq(&Rc::downgrade(&self.connection))
    }

    /// Runs one piece of SQLite work with the connection.
    fn with<T>(
        &self,
        work: impl FnOnce(&mut Connection) -> Result<T, BrowserProjectionStoreError>,
    ) -> Result<T, BrowserProjectionStoreError> {
        let _held = Turn::take().ok_or(BrowserProjectionStoreError::Reentered)?;
        let mut connection = self
            .connection
            .try_borrow_mut()
            .map_err(|_| BrowserProjectionStoreError::Reentered)?;
        work(&mut connection)
    }
}

impl ProjectionStore for BrowserProjectionStore {
    type Error = BrowserProjectionStoreError;

    type Batch = BrowserBatch;

    async fn begin(&self) -> Result<Self::Batch, Self::Error> {
        Ok(BrowserBatch::new(Rc::downgrade(&self.connection)))
    }

    async fn checkpoint(&self, id: &ProjectionId) -> Result<Checkpoint, Self::Error> {
        self.with(|connection| {
            let stored: Option<(i64, String)> = connection
                .query_row(
                    "SELECT position, authority FROM projection_checkpoint \
                     WHERE projection_id = ?",
                    [id.as_str()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let Some((through, authority)) = stored else {
                return Ok(Checkpoint::NeverRun);
            };
            let through = position(through)?;
            match authority.as_str() {
                LIVE => Ok(Checkpoint::Live { through }),
                REBUILDING => Ok(Checkpoint::Rebuilding { through }),
                _ => Err(BrowserProjectionStoreError::InvalidAuthority(authority)),
            }
        })
    }

    async fn commit(
        &self,
        batch: Self::Batch,
        id: &ProjectionId,
        position: SequencePosition,
        authority: Authority,
    ) -> Result<(), CommitError<Self::Error>> {
        if !self.began(&batch) {
            return Err(CommitError::ForeignBatch);
        }
        let ahead = self
            .with(|connection| commit(connection, &batch, id, position, authority))
            .map_err(CommitError::Store)?;
        match ahead {
            None => Ok(()),
            Some(current) => Err(CommitError::CheckpointRegression {
                current,
                attempted: position,
            }),
        }
    }

    async fn reset(
        &self,
        batch: Self::Batch,
        id: &ProjectionId,
    ) -> Result<(), ResetError<Self::Error>> {
        if !self.began(&batch) {
            return Err(ResetError::ForeignBatch);
        }
        let done = self
            .with(|connection| reset(connection, &batch, id))
            .map_err(ResetError::Store)?;
        if done {
            Ok(())
        } else {
            Err(ResetError::Refused)
        }
    }

    /// Nothing has reached SQLite, so this drops the statements.
    async fn rollback(&self, batch: Self::Batch) -> Result<(), Self::Error> {
        if self.began(&batch) {
            Ok(())
        } else {
            Err(BrowserProjectionStoreError::ForeignBatch)
        }
    }
}

/// Writes the rows and the checkpoint, unless the checkpoint is already past
/// `through`. Then it writes nothing and returns where the checkpoint is.
fn commit(
    connection: &mut Connection,
    batch: &BrowserBatch,
    id: &ProjectionId,
    through: SequencePosition,
    authority: Authority,
) -> Result<Option<SequencePosition>, BrowserProjectionStoreError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let stored: Option<i64> = transaction
        .query_row(
            "SELECT position FROM projection_checkpoint WHERE projection_id = ?",
            [id.as_str()],
            |row| row.get(0),
        )
        .optional()?;
    let current = stored.map(position).transpose()?;
    if current > Some(through) {
        return Ok(current);
    }

    batch.run(&transaction)?;
    let authority = match authority {
        Authority::Live => LIVE,
        // The enum may gain a case. A read model in a state this build has no
        // word for is not one to call finished.
        _ => REBUILDING,
    };
    transaction.execute(
        "INSERT INTO projection_checkpoint (projection_id, position, authority) VALUES (?, ?, ?) \
         ON CONFLICT (projection_id) DO UPDATE SET \
         position = excluded.position, authority = excluded.authority",
        rusqlite::params![id.as_str(), row::stored(through), authority],
    )?;
    transaction.commit()?;
    Ok(None)
}

/// Runs the statements and forgets the checkpoint. Returns `false`, having
/// written nothing, if the projection is protected.
fn reset(
    connection: &mut Connection,
    batch: &BrowserBatch,
    id: &ProjectionId,
) -> Result<bool, BrowserProjectionStoreError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if schema::is_protected(&transaction, id)? {
        return Ok(false);
    }
    batch.run(&transaction)?;
    transaction.execute(
        "DELETE FROM projection_checkpoint WHERE projection_id = ?",
        [id.as_str()],
    )?;
    transaction.commit()?;
    Ok(true)
}

fn position(stored: i64) -> Result<SequencePosition, BrowserProjectionStoreError> {
    row::to_position(stored).ok_or(BrowserProjectionStoreError::InvalidPosition(stored))
}
