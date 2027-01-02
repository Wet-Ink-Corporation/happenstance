//! A projection store in the Durable Object's own SQLite (#453).
//!
//! [`CloudflareProjectionStore`] keeps read models beside the log: the rows a
//! [`CloudflareBatch`] writes and the checkpoint that says how far they go commit
//! in one `transactionSync`, so neither can be durable without the other.
//!
//! # The batch is a list of steps, run at commit
//!
//! A Durable Object's transaction is a synchronous callback, and it cannot be
//! held open across an `.await`. The projection runner awaits between events, so
//! the batch cannot be a live transaction. It is an owned list instead, run in
//! order inside the transaction [`commit`](ProjectionStore::commit) opens.
//!
//! A step is a statement ([`push`](CloudflareBatch::push)) or a closure handed
//! the object's SQL ([`push_step`](CloudflareBatch::push_step)). **A closure is
//! how a projection reads its own earlier writes.** It runs after every step
//! queued before it, inside the same transaction, so it sees their rows and
//! whatever was committed before the batch began.
//!
//! There is no `batch.query(…)` that answers while the batch is being filled,
//! because nothing has been written at that point. It would have to answer from
//! committed state, which PS-12 forbids: a projection that reads a total and
//! writes it back would lose every increment but the last. Replaying the queue in
//! a transaction that is then rolled back, once for each query, would answer
//! correctly. It would also write the queue again for every read, and Cloudflare
//! bills rows written.
//!
//! # Rows in one transaction with an append
//!
//! [`commit_sync`](CloudflareProjectionStore::commit_sync) is the same commit
//! without the `async`, so it can run inside a transaction of the caller's own
//! beside [`append_sync`](crate::CloudflareEventStore::append_sync). Its
//! documentation says when that is safe.
//!
//! # The schema this store owns
//!
//! ```sql
//! CREATE TABLE projection_checkpoint (
//!     projection_id TEXT NOT NULL PRIMARY KEY,
//!     position      TEXT NOT NULL,
//!     authority     TEXT NOT NULL
//! ) WITHOUT ROWID;
//!
//! CREATE TABLE projection_protection (
//!     projection_id TEXT NOT NULL PRIMARY KEY
//! ) WITHOUT ROWID;
//! ```
//!
//! `position` is decimal text because a checkpoint is not always a position this
//! object's log assigned. `happenstance`'s runner first records which log it reads
//! as a checkpoint at a 63-bit fingerprint, and Workers SQL carries an integer
//! exactly only to 2^53 − 1. Text carries every [`SequencePosition`]. In a query of
//! your own, order by `CAST(position AS INTEGER)`: as text, `'10'` sorts before
//! `'9'`.
//!
//! The absence of a checkpoint row is [`Checkpoint::NeverRun`]. A
//! `projection_protection` row marks a projection
//! [`reset`](ProjectionStore::reset) refuses (PS-18), written through
//! [`protect_from_reset`](CloudflareProjectionStore::protect_from_reset). A store
//! built over a [`TableNamespace`] prefixes both names with it. The read model's
//! own tables are the application's, and it creates them.
//!
//! Under `feature = "conformance"` one more table appears, `projection_probe`,
//! which is the conformance suite's read model. It is behind that feature and not
//! a run-time flag, so it cannot reach an application's object.
//!
//! # Cancellation
//!
//! No method here awaits anything, so a future polled once has finished: a
//! dropped `commit` has committed, has rolled back, or never started.
//!
//! # A long replay holds up the object
//!
//! For the same reason `happenstance`'s `run_projection` never waits either, and
//! every other request queues until it has reached the end of the log. In an object
//! that is in use, sleep on a real timer in `Projection::apply` every few hundred
//! events.
//!
//! Then let only one run or reset of a view go at a time, because either can start
//! during a sleep. A second run applies the same events again. A
//! [`reset`](ProjectionStore::reset) deletes rows that the sleeping run does not
//! write again, and that run's next commit then marks the view complete. Neither is
//! an error. The repository's guide *Run on a Durable Object* shows the sleep and a
//! flag for this.

use std::rc::Rc;

use happenstance_core::{
    Authority, Checkpoint, CommitError, ProjectionId, ProjectionStore, ResetError, SequencePosition,
};
use worker::worker_sys::DurableObjectState;

use crate::namespace::TableNamespace;
use crate::sql_storage::{SqlStorage, SqlValue};
use crate::transaction::{Settled, Transactions, bind_object_state};

mod batch;
mod error;
#[cfg(feature = "conformance")]
mod probe;
mod protection;

pub use batch::CloudflareBatch;
pub use error::CloudflareProjectionStoreError;

/// [`Authority::Live`] as it is stored.
const AUTHORITY_LIVE: &str = "live";

/// [`Authority::Rebuilding`] as it is stored.
const AUTHORITY_REBUILDING: &str = "rebuilding";

/// The names this store's statements are rendered with.
///
/// Every name ends in a word no table of the event store ends in, so a
/// projection store and an event store under one namespace share nothing.
#[derive(Debug)]
struct ProjectionTables {
    checkpoint: String,
    protection: String,
    #[cfg(feature = "conformance")]
    probe: String,
}

impl ProjectionTables {
    /// The names under `prefix`, which is empty or ends in `_`.
    fn prefixed(prefix: &str) -> Self {
        Self {
            checkpoint: format!("{prefix}projection_checkpoint"),
            protection: format!("{prefix}projection_protection"),
            #[cfg(feature = "conformance")]
            probe: format!("{prefix}projection_probe"),
        }
    }
}

/// A projection store over one Durable Object's SQLite storage.
///
/// Implements the bare [`ProjectionStore`], as
/// [`CloudflareEventStore`](crate::CloudflareEventStore) implements the bare
/// event store. Built only from the object's [`DurableObjectState`], because
/// that is where `transactionSync` lives: a store that could not commit
/// atomically cannot be constructed.
///
/// `Clone` aliases the same store, so a clone accepts a batch its origin began.
/// A second store built over the same object is a different one, and refuses it
/// with [`CommitError::ForeignBatch`].
///
/// # Examples
///
/// ```no_run
/// use happenstance_cloudflare::SqlValue;
/// use happenstance_cloudflare::happenstance_core::{
///     Authority, ProjectionId, ProjectionStore, SequencePosition,
/// };
/// use happenstance_cloudflare::projection_store::CloudflareProjectionStore;
/// use happenstance_cloudflare::worker::State;
///
/// # async fn build(state: &State, through: SequencePosition)
/// # -> Result<(), Box<dyn std::error::Error>> {
/// let models = CloudflareProjectionStore::from_object_state(state.as_raw())?;
/// models.migrate()?;
///
/// let mut batch = models.begin().await?;
/// batch.push(
///     "INSERT INTO balance (account, amount) VALUES (?1, ?2) \
///      ON CONFLICT (account) DO UPDATE SET amount = amount + excluded.amount",
///     [SqlValue::Text("a".to_owned()), SqlValue::Integer(7)],
/// );
/// models
///     .commit(batch, &ProjectionId::new("balances")?, through, Authority::Live)
///     .await?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct CloudflareProjectionStore {
    /// The object's SQL storage.
    sql: SqlStorage,
    /// The object's synchronous transaction.
    transactions: Transactions,
    /// This store's table names. `Rc`, so a clone of the store copies none.
    tables: Rc<ProjectionTables>,
    /// Which store this is, shared with its clones and with every batch it
    /// begins, and compared by address.
    ///
    /// A batch holds the `Rc`, so the address cannot be freed and given to
    /// another store while the batch is alive. A counter would work too, and
    /// would be a `static` in an adapter that has none.
    identity: Rc<()>,
}

impl CloudflareProjectionStore {
    /// A projection store over the object `state` belongs to, keeping its
    /// checkpoints in the unprefixed tables.
    ///
    /// Borrows `state`, and keeps handles onto the object's storage. Issues no
    /// statement: call [`migrate`](Self::migrate) before the first use.
    ///
    /// # Errors
    ///
    /// [`CloudflareProjectionStoreError::Sql`] if reading `state.storage` or
    /// `storage.transactionSync` throws, or if `transactionSync` is absent or not
    /// a function.
    pub fn from_object_state(
        state: &DurableObjectState,
    ) -> Result<Self, CloudflareProjectionStoreError> {
        Self::over_object_state(state, ProjectionTables::prefixed(""))
    }

    /// [`from_object_state`](Self::from_object_state), keeping its checkpoints in
    /// `namespace`'s own tables, as
    /// [`CloudflareEventStore::namespaced`](crate::CloudflareEventStore::namespaced)
    /// keeps its log. The read model's own tables are not prefixed: the
    /// application names them.
    ///
    /// # Errors
    ///
    /// [`from_object_state`](Self::from_object_state)'s.
    pub fn namespaced_from_object_state(
        state: &DurableObjectState,
        namespace: &TableNamespace,
    ) -> Result<Self, CloudflareProjectionStoreError> {
        let prefix = format!("{}_", namespace.as_str());
        Self::over_object_state(state, ProjectionTables::prefixed(&prefix))
    }

    /// The one path both constructors take.
    fn over_object_state(
        state: &DurableObjectState,
        tables: ProjectionTables,
    ) -> Result<Self, CloudflareProjectionStoreError> {
        let (sql, storage) = bind_object_state(state)?;
        Ok(Self {
            sql,
            transactions: Transactions::of(storage)?,
            tables: Rc::new(tables),
            identity: Rc::new(()),
        })
    }

    /// Creates this store's tables where they are absent.
    ///
    /// Idempotent, so call it wherever the object calls
    /// [`CloudflareEventStore::migrate`](crate::CloudflareEventStore::migrate). It
    /// does not create the read model's tables.
    ///
    /// # Errors
    ///
    /// [`CloudflareProjectionStoreError::Sql`] if a statement fails.
    pub fn migrate(&self) -> Result<(), CloudflareProjectionStoreError> {
        self.sql.exec(
            &format!(
                "CREATE TABLE IF NOT EXISTS {} (\
                 projection_id TEXT NOT NULL PRIMARY KEY, \
                 position TEXT NOT NULL, \
                 authority TEXT NOT NULL) WITHOUT ROWID",
                self.tables.checkpoint
            ),
            &[],
        )?;
        self.sql.exec(
            &format!(
                "CREATE TABLE IF NOT EXISTS {} (\
                 projection_id TEXT NOT NULL PRIMARY KEY) WITHOUT ROWID",
                self.tables.protection
            ),
            &[],
        )?;
        #[cfg(feature = "conformance")]
        self.create_probe_table()?;
        Ok(())
    }

    /// An empty batch of this store's.
    ///
    /// [`begin`](ProjectionStore::begin) without the `async`, for use inside a
    /// transaction of the caller's own.
    #[must_use]
    pub fn batch(&self) -> CloudflareBatch {
        CloudflareBatch::begun_by(Rc::clone(&self.identity))
    }

    /// How far `id` has been brought, and whether its rows are authoritative.
    ///
    /// [`checkpoint`](ProjectionStore::checkpoint) without the `async`.
    ///
    /// # Errors
    ///
    /// * [`CloudflareProjectionStoreError::Sql`] if the statement fails.
    /// * [`CloudflareProjectionStoreError::StoredPosition`] or
    ///   [`InvalidAuthority`](CloudflareProjectionStoreError::InvalidAuthority) if
    ///   the row holds something this build cannot read. Neither is resolved to a
    ///   default, because every default is a claim about rows nobody can vouch
    ///   for.
    pub fn checkpoint_sync(
        &self,
        id: &ProjectionId,
    ) -> Result<Checkpoint, CloudflareProjectionStoreError> {
        let Some((through, authority)) = self.recorded(id)? else {
            return Ok(Checkpoint::NeverRun);
        };
        match authority {
            SqlValue::Text(text) if text == AUTHORITY_LIVE => Ok(Checkpoint::Live { through }),
            SqlValue::Text(text) if text == AUTHORITY_REBUILDING => {
                Ok(Checkpoint::Rebuilding { through })
            }
            stored => Err(CloudflareProjectionStoreError::InvalidAuthority { stored }),
        }
    }

    /// Runs `batch` and moves `id`'s checkpoint to `position`, as one unit,
    /// synchronously.
    ///
    /// [`commit`](ProjectionStore::commit) without the `async`: the same checks,
    /// the same rows and the same errors.
    ///
    /// # Inside a transaction of your own
    ///
    /// Called from inside the object's own `transactionSync`, this opens a nested
    /// one, and the rows and the checkpoint become durable when yours commits. That
    /// makes one unit of an
    /// [`append_sync`](crate::CloudflareEventStore::append_sync), the rows that
    /// show it, and their checkpoint, so a read straight after the write is
    /// current.
    ///
    /// Two things have to be right, and nothing here can check either.
    ///
    /// **Advance the checkpoint only past events you projected.** The checkpoint
    /// says every event up to `position` was considered, and the runner never
    /// looks at one again. So, inside the transaction and before the append, ask
    /// whether an event this projection wants lies past its checkpoint, with
    /// [`is_violated_sync`](crate::CloudflareEventStore::is_violated_sync). If one
    /// does, the projection is behind: append, commit no batch, and let the runner
    /// catch up. Comparing the checkpoint with the head of the log is not the same
    /// question. The runner stops at the last event the projection wants, so one
    /// unrelated event after it would leave the two different for good.
    ///
    /// The query you ask with has to be at least as wide as the projection. Build
    /// it from the event's `EVENT_TYPES` and the projection's `scopes()`. If it
    /// leaves out a type or a scope the projection reads, a missed event of that
    /// kind looks like nothing missed: the commit moves the checkpoint past it, no
    /// error is raised, and the row stays wrong until a rebuild. A query that is
    /// too wide only leaves more commits to the runner.
    ///
    /// **Use the runner's name for the checkpoint.** `run_projection` keeps it
    /// under `happenstance::checkpoint_id(&projection)`, not under
    /// `projection.id()`. For a view the runner also maintains, pass that id here
    /// and to [`checkpoint_sync`](Self::checkpoint_sync). Under any other name the
    /// runner finds no checkpoint, replays the log over rows that already count
    /// it, and doubles every total.
    ///
    /// An error from here does not end your transaction. Return it from the
    /// callback, or the events commit without their rows.
    ///
    /// # Examples
    ///
    /// A deposit whose balance is current as soon as it commits, whenever the
    /// projection has kept up. `wanted` selects what the projection does: the same
    /// event types, and the same tags if it is scoped.
    ///
    /// ```no_run
    /// use happenstance_cloudflare::happenstance_core::{
    ///     AppendCondition, Authority, Checkpoint, Event, ProjectionId, Query,
    /// };
    /// use happenstance_cloudflare::projection_store::CloudflareProjectionStore;
    /// use happenstance_cloudflare::worker::{self, State};
    /// use happenstance_cloudflare::{CloudflareEventStore, SqlValue};
    ///
    /// fn failed(error: impl std::fmt::Display) -> worker::Error {
    ///     worker::Error::RustError(error.to_string())
    /// }
    ///
    /// fn deposit(
    ///     state: &State,
    ///     log: &CloudflareEventStore,
    ///     models: &CloudflareProjectionStore,
    ///     // `happenstance::checkpoint_id(&projection)?`
    ///     checkpoint_id: &ProjectionId,
    ///     wanted: Query,
    ///     event: Event,
    ///     amount: i64,
    /// ) -> worker::Result<()> {
    ///     state.storage().transaction_sync(|| {
    ///         let through = match models.checkpoint_sync(checkpoint_id).map_err(failed)? {
    ///             Checkpoint::NeverRun => Some(None),
    ///             Checkpoint::Live { through } => Some(Some(through)),
    ///             // A rebuild is in flight, and its rows are the runner's.
    ///             _ => None,
    ///         };
    ///         let caught_up = match through {
    ///             Some(through) => {
    ///                 let missed = AppendCondition::new(wanted).after_every_guard_opt(through);
    ///                 !log.is_violated_sync(&missed).map_err(failed)?
    ///             }
    ///             None => false,
    ///         };
    ///
    ///         let position = log.append_sync(&[event], None).map_err(failed)?;
    ///         if caught_up {
    ///             let mut batch = models.batch();
    ///             batch.push(
    ///                 "INSERT INTO balance (account, amount) VALUES ('a', ?1) \
    ///                  ON CONFLICT (account) DO UPDATE SET amount = amount + excluded.amount",
    ///                 [SqlValue::Integer(amount)],
    ///             );
    ///             models
    ///                 .commit_sync(batch, checkpoint_id, position, Authority::Live)
    ///                 .map_err(failed)?;
    ///         }
    ///         Ok(())
    ///     })
    /// }
    /// ```
    ///
    /// # Errors
    ///
    /// * [`CommitError::ForeignBatch`] if another store began `batch`, before any
    ///   statement.
    /// * [`CommitError::CheckpointRegression`] if `position` is below the recorded
    ///   checkpoint, before any step runs. An equal position is accepted (PS-22).
    /// * [`CommitError::Store`] if a step or a statement failed, if the
    ///   transaction did not commit, or if the recorded row cannot be read.
    ///
    /// After any of them, neither the read model nor the checkpoint has moved.
    pub fn commit_sync(
        &self,
        batch: CloudflareBatch,
        id: &ProjectionId,
        position: SequencePosition,
        authority: Authority,
    ) -> Result<(), CommitError<CloudflareProjectionStoreError>> {
        if !batch.was_begun_by(&self.identity) {
            return Err(CommitError::ForeignBatch);
        }
        let settled = self.transactions.run(|| {
            if let Some((current, _)) = self.recorded(id).map_err(CommitError::Store)?
                && position < current
            {
                return Err(CommitError::CheckpointRegression {
                    current,
                    attempted: position,
                });
            }
            batch.run(&self.sql).map_err(CommitError::Store)?;
            self.record(id, position, authority)
                .map_err(CommitError::Store)
        });
        match settled {
            Settled::Committed(()) => Ok(()),
            Settled::RolledBack(error) => Err(error),
            Settled::Primitive(error) => Err(CommitError::Store(error.into())),
        }
    }

    /// `id`'s checkpoint row: its position, and its authority as stored.
    ///
    /// The regression check needs the position alone, whatever the authority
    /// says, so the authority is not decoded here.
    fn recorded(
        &self,
        id: &ProjectionId,
    ) -> Result<Option<(SequencePosition, SqlValue)>, CloudflareProjectionStoreError> {
        let mut rows = self.sql.exec(
            &format!(
                "SELECT position, authority FROM {} WHERE projection_id = ?",
                self.tables.checkpoint
            ),
            &[key(id)],
        )?;
        let Some(row) = rows.next_row().transpose()? else {
            return Ok(None);
        };
        match row.values() {
            [position, authority] => Ok(Some((decode_position(position)?, authority.clone()))),
            values => Err(CloudflareProjectionStoreError::RowShape {
                expected: 2,
                actual: values.len(),
            }),
        }
    }

    /// Writes `id`'s checkpoint row.
    fn record(
        &self,
        id: &ProjectionId,
        position: SequencePosition,
        authority: Authority,
    ) -> Result<(), CloudflareProjectionStoreError> {
        self.sql.exec(
            &format!(
                "INSERT INTO {} (projection_id, position, authority) VALUES (?, ?, ?) \
                 ON CONFLICT (projection_id) DO UPDATE SET \
                 position = excluded.position, authority = excluded.authority",
                self.tables.checkpoint
            ),
            &[
                key(id),
                SqlValue::Text(position.get().to_string()),
                SqlValue::Text(stored_authority(authority).to_owned()),
            ],
        )?;
        Ok(())
    }
}

impl ProjectionStore for CloudflareProjectionStore {
    type Error = CloudflareProjectionStoreError;

    type Batch = CloudflareBatch;

    async fn begin(&self) -> Result<Self::Batch, Self::Error> {
        Ok(self.batch())
    }

    async fn checkpoint(&self, id: &ProjectionId) -> Result<Checkpoint, Self::Error> {
        self.checkpoint_sync(id)
    }

    async fn commit(
        &self,
        batch: Self::Batch,
        id: &ProjectionId,
        position: SequencePosition,
        authority: Authority,
    ) -> Result<(), CommitError<Self::Error>> {
        self.commit_sync(batch, id, position, authority)
    }

    /// Runs `batch`, which carries the caller's own deletes, and removes `id`'s
    /// checkpoint row, as one unit.
    ///
    /// # Errors
    ///
    /// * [`ResetError::ForeignBatch`] if another store began `batch`, before any
    ///   statement.
    /// * [`ResetError::Refused`] if `id` is protected. The mark is read before any
    ///   step runs, so nothing was written (PS-18).
    /// * [`ResetError::Store`] if a step or a statement failed, or the transaction
    ///   did not commit.
    async fn reset(
        &self,
        batch: Self::Batch,
        id: &ProjectionId,
    ) -> Result<(), ResetError<Self::Error>> {
        if !batch.was_begun_by(&self.identity) {
            return Err(ResetError::ForeignBatch);
        }
        let settled = self.transactions.run(|| {
            if self
                .is_protected_from_reset(id)
                .map_err(ResetError::Store)?
            {
                return Err(ResetError::Refused);
            }
            batch.run(&self.sql).map_err(ResetError::Store)?;
            self.sql
                .exec(
                    &format!(
                        "DELETE FROM {} WHERE projection_id = ?",
                        self.tables.checkpoint
                    ),
                    &[key(id)],
                )
                .map(drop)
                .map_err(|error| ResetError::Store(error.into()))
        });
        match settled {
            Settled::Committed(()) => Ok(()),
            Settled::RolledBack(error) => Err(error),
            Settled::Primitive(error) => Err(ResetError::Store(error.into())),
        }
    }

    /// Discards the batch. None of its steps has run, so there is nothing to
    /// undo.
    ///
    /// # Errors
    ///
    /// [`CloudflareProjectionStoreError::ForeignBatch`] if another store began it.
    async fn rollback(&self, batch: Self::Batch) -> Result<(), Self::Error> {
        if batch.was_begun_by(&self.identity) {
            Ok(())
        } else {
            Err(CloudflareProjectionStoreError::ForeignBatch)
        }
    }
}

/// `id` as the key both tables use: its bytes, under SQLite's default binary
/// collation (PS-39).
fn key(id: &ProjectionId) -> SqlValue {
    SqlValue::Text(id.as_str().to_owned())
}

/// A stored position, or the error that carries what was stored instead.
fn decode_position(stored: &SqlValue) -> Result<SequencePosition, CloudflareProjectionStoreError> {
    match stored {
        SqlValue::Text(digits) => digits.parse().ok().and_then(SequencePosition::new),
        _ => None,
    }
    .ok_or_else(|| CloudflareProjectionStoreError::StoredPosition {
        stored: stored.clone(),
    })
}

/// An [`Authority`] as the text this schema stores.
///
/// [`Authority`] is `#[non_exhaustive]`. A variant this build has never heard of
/// is stored as `rebuilding`, because "not authoritative" is the claim a reader
/// can recover from.
fn stored_authority(authority: Authority) -> &'static str {
    match authority {
        Authority::Live => AUTHORITY_LIVE,
        _ => AUTHORITY_REBUILDING,
    }
}

#[cfg(all(test, target_arch = "wasm32"))]
mod tests;
