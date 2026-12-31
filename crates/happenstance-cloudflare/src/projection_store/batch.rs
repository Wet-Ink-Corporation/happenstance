//! The write set: an owned list of steps, run in order inside the commit's
//! transaction.

use core::fmt;
use std::borrow::Cow;
use std::rc::Rc;

use super::CloudflareProjectionStoreError;
use crate::sql_storage::{SqlStorage, SqlValue};

/// A closure queued by [`CloudflareBatch::push_step`].
///
/// `Box<dyn FnOnce>` because one batch holds closures of different types, and
/// each runs at most once. A generic parameter on the batch instead would give
/// every combination of steps its own batch type, which the port's one
/// associated `Batch` type cannot name.
type Closure = Box<dyn FnOnce(&SqlStorage) -> Result<(), CloudflareProjectionStoreError>>;

/// One queued piece of work.
enum Step {
    /// A statement and the values bound to it.
    Statement {
        /// `Cow`, so a statement written in source is not copied.
        sql: Cow<'static, str>,
        params: Vec<SqlValue>,
    },
    /// Work that has to look before it writes.
    Closure(Closure),
}

/// The write set of a [`CloudflareProjectionStore`](super::CloudflareProjectionStore).
///
/// Nothing runs while it is being filled. The steps run in the order they were
/// queued, inside the transaction that also moves the checkpoint, and if one
/// fails none of them happened. Dropping the batch discards it.
///
/// Only a store makes one, through
/// [`begin`](happenstance_core::ProjectionStore::begin) or
/// [`batch`](super::CloudflareProjectionStore::batch), so every batch carries the
/// identity of the store it belongs to.
pub struct CloudflareBatch {
    steps: Vec<Step>,
    /// The identity of the store that began this batch.
    begun_by: Rc<()>,
}

impl CloudflareBatch {
    /// An empty batch of the store `begun_by` identifies.
    pub(super) fn begun_by(begun_by: Rc<()>) -> Self {
        Self {
            steps: Vec::new(),
            begun_by,
        }
    }

    /// Whether the store `identity` identifies began this batch.
    pub(super) fn was_begun_by(&self, identity: &Rc<()>) -> bool {
        Rc::ptr_eq(&self.begun_by, identity)
    }

    /// Queues a statement, with its values bound beside it.
    ///
    /// The text is `&'static str`, so it can only be a statement that is written
    /// in the source. That keeps event data out of it: payloads reach a projection
    /// unvalidated, and one spliced into SQL would run inside the transaction that
    /// records it as processed.
    ///
    /// ```
    /// use happenstance_cloudflare::SqlValue;
    /// use happenstance_cloudflare::projection_store::CloudflareBatch;
    ///
    /// fn close(batch: &mut CloudflareBatch, account: &str) {
    ///     batch.push(
    ///         "DELETE FROM balance WHERE account = ?1",
    ///         [SqlValue::Text(account.to_owned())],
    ///     );
    /// }
    /// ```
    ///
    /// The same statement with the value spliced in does not compile:
    ///
    /// ```compile_fail,E0308
    /// use happenstance_cloudflare::projection_store::CloudflareBatch;
    ///
    /// fn close(batch: &mut CloudflareBatch, account: &str) {
    ///     batch.push(
    ///         format!("DELETE FROM balance WHERE account = '{account}'"),
    ///         [],
    ///     );
    /// }
    /// ```
    ///
    /// Bind one value for each placeholder number the statement uses. The batch
    /// does not count them: the runtime refuses a mismatch when the statement
    /// runs, which fails the commit and moves nothing.
    ///
    /// An integer past 2^53 − 1 does not survive the binding exactly, because
    /// Workers SQL carries integers as JavaScript numbers. Bind it as text.
    pub fn push(&mut self, sql: &'static str, params: impl IntoIterator<Item = SqlValue>) {
        self.steps.push(Step::Statement {
            sql: Cow::Borrowed(sql),
            params: params.into_iter().collect(),
        });
    }

    /// Queues a statement whose text was computed.
    ///
    /// For a statement whose *shape* depends on a run-time value, such as an
    /// `IN (…)` list as long as the keys being written. Build the placeholders
    /// from the same collection as the values.
    ///
    /// # Security
    ///
    /// The guarantee [`push`](Self::push) makes in its signature is the caller's to
    /// keep here: **splice no value into `sql`**, only placeholders.
    pub fn push_raw_sql(
        &mut self,
        sql: impl Into<String>,
        params: impl IntoIterator<Item = SqlValue>,
    ) {
        self.steps.push(Step::Statement {
            sql: Cow::Owned(sql.into()),
            params: params.into_iter().collect(),
        });
    }

    /// Queues a closure that reads the object's SQL and then writes to it.
    ///
    /// For a row whose next value depends on its present one in a way a single
    /// statement cannot say. `step` runs at commit, after every step queued before
    /// it and in the same transaction, so what it reads includes this batch's own
    /// earlier writes. That holds however many events the runner puts in one
    /// batch.
    ///
    /// `step` is `'static`: it runs after this call has returned, so it owns what
    /// it needs, usually by being a `move` closure over values decoded from the
    /// event.
    ///
    /// Use only the [`SqlStorage`] it is handed, and only for the read model. It
    /// must not change state outside the transaction, because a rollback cannot
    /// undo that. It cannot open a transaction through `exec`, which the runtime
    /// refuses.
    ///
    /// # Examples
    ///
    /// The highest bid, and who it displaced:
    ///
    /// ```
    /// use happenstance_cloudflare::SqlValue;
    /// use happenstance_cloudflare::projection_store::CloudflareBatch;
    ///
    /// fn bid(batch: &mut CloudflareBatch, lot: String, bidder: String, amount: i64) {
    ///     batch.push_step(move |sql| {
    ///         let mut rows = sql.exec(
    ///             "SELECT bidder, amount FROM highest_bid WHERE lot = ?1",
    ///             &[SqlValue::Text(lot.clone())],
    ///         )?;
    ///         if let Some(row) = rows.next_row().transpose()?
    ///             && let [SqlValue::Text(outbid), SqlValue::Integer(highest)] = row.values()
    ///         {
    ///             if *highest >= amount {
    ///                 return Ok(());
    ///             }
    ///             sql.exec(
    ///                 "INSERT INTO outbid (lot, bidder) VALUES (?1, ?2)",
    ///                 &[SqlValue::Text(lot.clone()), SqlValue::Text(outbid.clone())],
    ///             )?;
    ///         }
    ///         sql.exec(
    ///             "INSERT INTO highest_bid (lot, bidder, amount) VALUES (?1, ?2, ?3) \
    ///              ON CONFLICT (lot) DO UPDATE SET \
    ///              bidder = excluded.bidder, amount = excluded.amount",
    ///             &[
    ///                 SqlValue::Text(lot),
    ///                 SqlValue::Text(bidder),
    ///                 SqlValue::Integer(amount),
    ///             ],
    ///         )?;
    ///         Ok(())
    ///     });
    /// }
    /// ```
    ///
    /// # When a step fails
    ///
    /// Return [`CloudflareProjectionStoreError::step`] for a refusal of the step's
    /// own, rather than of a statement. The commit fails, and none of the batch is
    /// kept.
    ///
    /// Under `run_projection` this happens after `apply` has returned, so
    /// `Projection::on_error` is **not** asked about it: a projection that skips
    /// events it cannot use still stops here, on every run. Refuse what you can in
    /// `apply`. The commit names the step by its index and not by its event, so
    /// put the event's position in the step's own error.
    pub fn push_step(
        &mut self,
        step: impl FnOnce(&SqlStorage) -> Result<(), CloudflareProjectionStoreError> + 'static,
    ) {
        self.steps.push(Step::Closure(Box::new(step)));
    }

    /// How many steps are queued.
    #[must_use]
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    /// Whether nothing is queued.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Runs every step against `sql`, in order, stopping at the first failure.
    ///
    /// Call it only inside a transaction: the steps before a failure have
    /// already written.
    pub(super) fn run(self, sql: &SqlStorage) -> Result<(), CloudflareProjectionStoreError> {
        for (index, step) in self.steps.into_iter().enumerate() {
            let ran = match step {
                Step::Statement {
                    sql: statement,
                    params,
                } => sql
                    .exec(&statement, &params)
                    .map(drop)
                    .map_err(CloudflareProjectionStoreError::from),
                Step::Closure(step) => step(sql),
            };
            ran.map_err(|error| CloudflareProjectionStoreError::AtStep {
                index,
                source: Box::new(error),
            })?;
        }
        Ok(())
    }
}

/// Written by hand because a closure has no `Debug`. It shows no bound value
/// either: those are decoded event data, and a batch gets logged.
impl fmt::Debug for CloudflareBatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloudflareBatch")
            .field("steps", &self.steps.len())
            .finish_non_exhaustive()
    }
}
