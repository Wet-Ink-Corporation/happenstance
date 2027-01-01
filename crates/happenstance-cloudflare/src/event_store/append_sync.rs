//! The append itself, as a plain `fn` (#555).
//!
//! [`EventStore::append`](happenstance_core::EventStore::append) is `async`
//! because other stores have something to wait for. This one does not, so the
//! work lives here and the port's method calls it. That makes "an append never
//! suspends" a fact the compiler holds rather than a comment: a body that is not
//! `async` cannot contain an `.await`. It is also what lets a caller append from
//! inside `transactionSync`, whose callback has to return before anything else
//! runs.
//!
//! A child of `event_store` so that it reaches the ceilings, the condition and
//! the row writer without widening any of them.

use happenstance_core::{AppendCondition, AppendError, ConditionViolated, Event, SequencePosition};

use super::{CloudflareEventStore, CloudflareEventStoreError, classify_write, now};

impl CloudflareEventStore {
    /// Appends `events` under `condition`, synchronously.
    ///
    /// [`EventStore::append`](happenstance_core::EventStore::append) with the
    /// `async` taken off: the same checks, the same rows and the same errors.
    /// Call it from inside the object's own
    /// [`transactionSync`](https://developers.cloudflare.com/durable-objects/api/sqlite-storage-api/#transactionsync)
    /// to commit events together with rows of your own. That callback is
    /// synchronous, so it cannot await the port's method.
    ///
    /// The condition is evaluated inside the transaction, so it sees events the
    /// same transaction appended earlier.
    ///
    /// # When the transaction rolls back
    ///
    /// Every event this call wrote is removed with the rest of the transaction,
    /// and the store is left as it was before the transaction began, usable
    /// through every handle. The position counter rolls back too, so **the
    /// position returned here is not final until the transaction commits**: after
    /// a rollback the next append hands the same position to a different event.
    /// Do not send it, log it or build an
    /// [`EventId`](happenstance_core::EventId) from it inside the callback.
    /// Return it from the callback instead. For the same reason, do not carry a
    /// read started inside the callback out of it.
    ///
    /// # When this returns an error
    ///
    /// None of `events` is in the log, exactly as when `append` fails. The
    /// error does not end the transaction, though: a callback that ignores it
    /// and returns `Ok` commits its own rows without the events. Return the
    /// error, usually with `?`, to roll both back.
    ///
    /// # Errors
    ///
    /// [`EventStore::append`](happenstance_core::EventStore::append)'s:
    /// [`AppendError::NoEvents`] for an empty batch,
    /// [`AppendError::ExceedsStoreLimit`] past a declared ceiling,
    /// [`AppendError::ConditionViolated`] when a guard matches, and
    /// [`AppendError::Store`] when a statement fails.
    ///
    /// # Examples
    ///
    /// An account's balance, kept in a table beside the log. `worker`'s
    /// `transaction_sync` fixes the callback's error at `worker::Error`, so the
    /// refusal is carried out through a variable of its own, which keeps "someone
    /// else got there first" apart from a storage failure.
    ///
    /// ```no_run
    /// use happenstance_cloudflare::happenstance_core::{
    ///     AppendCondition, AppendError, Event, SequencePosition,
    /// };
    /// use happenstance_cloudflare::worker::{self, State};
    /// use happenstance_cloudflare::{
    ///     CloudflareEventStore, CloudflareEventStoreError, SqlStorage, SqlValue,
    /// };
    ///
    /// type Refused = AppendError<CloudflareEventStoreError>;
    ///
    /// fn deposit(
    ///     state: &State,
    ///     event: Event,
    ///     guard: &AppendCondition,
    ///     amount: i64,
    /// ) -> worker::Result<Result<SequencePosition, Refused>> {
    ///     let sql = SqlStorage::from_state(state);
    ///     let store = CloudflareEventStore::new(sql.clone());
    ///
    ///     let mut refused = None;
    ///     let committed = state.storage().transaction_sync(|| {
    ///         let position = store.append_sync(&[event], Some(guard)).map_err(|error| {
    ///             let message = error.to_string();
    ///             refused = Some(error);
    ///             worker::Error::RustError(message)
    ///         })?;
    ///         sql.exec(
    ///             "UPDATE account SET balance = balance + ?",
    ///             &[SqlValue::Integer(amount)],
    ///         )
    ///         .map_err(|error| worker::Error::RustError(error.to_string()))?;
    ///         Ok(position)
    ///     });
    ///
    ///     match (committed, refused) {
    ///         (Ok(position), _) => Ok(Ok(position)),
    ///         // The append said no, so nothing was written.
    ///         (Err(_), Some(refused)) => Ok(Err(refused)),
    ///         // The account's own row failed, or the commit did. The event went
    ///         // with it.
    ///         (Err(error), None) => Err(error),
    ///     }
    /// }
    /// ```
    pub fn append_sync(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<CloudflareEventStoreError>> {
        // The order of refusals is a conformance property, not an
        // implementation detail. An empty batch is refused **before** the
        // condition is evaluated, so a caller whose retry loop branches on
        // `is_condition_violated` terminates instead of retrying a batch that
        // will still be empty next time.
        if events.is_empty() {
            return Err(AppendError::NoEvents);
        }
        self.check_ceilings(events)?;

        let store_id = self.incarnation().map_err(AppendError::Store)?;

        // Nothing can be awaited in a plain `fn`, so the object cannot yield to
        // its event loop between the probe and the insert. That is what makes
        // the pair atomic on this runtime.
        if let Some(condition) = condition
            && let Some(conflict) = self.evaluate(condition).map_err(AppendError::Store)?
        {
            return Err(AppendError::ConditionViolated(ConditionViolated::at(
                conflict,
            )));
        }

        self.write_batch(store_id, events, now())
            .map_err(classify_write)
    }

    /// Whether an event in the log violates `condition`, synchronously.
    ///
    /// The probe [`append_sync`](Self::append_sync) makes, without the append. It
    /// answers "has anything matching this query landed since that position?", for
    /// a caller inside its own transaction who does something other than append
    /// with the answer. It counts events the same transaction appended.
    ///
    /// The answer holds until the transaction ends, or until the next `.await`
    /// outside one. To guard an append, pass the condition to the append.
    ///
    /// # Errors
    ///
    /// [`CloudflareEventStoreError::Sql`] if a statement fails, and
    /// [`CloudflareEventStoreError::StoredPosition`] if a stored position is not a
    /// usable one.
    pub fn is_violated_sync(
        &self,
        condition: &AppendCondition,
    ) -> Result<bool, CloudflareEventStoreError> {
        self.evaluate(condition).map(|conflict| conflict.is_some())
    }
}

#[cfg(all(test, target_arch = "wasm32"))]
mod tests;
