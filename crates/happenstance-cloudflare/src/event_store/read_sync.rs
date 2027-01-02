//! The read as a plain iterator (#803).
//!
//! [`EventStore::read`](happenstance_core::EventStore::read) returns a stream
//! because other stores have something to wait for. This one does not, and a
//! caller inside `transactionSync` cannot await, so it would have to poll the
//! stream by hand and rely on a promise nobody made.
//!
//! The iterator is the stream with the polling taken off, not a second reader:
//! both call [`SqlRowStream::advance`].

use core::iter::FusedIterator;

use happenstance_core::{Query, ReadOptions, SequencedEvent};

use super::{CloudflareEventStore, CloudflareEventStoreError, SqlRowStream};

/// [`CloudflareEventStore::read_sync`]'s iterator.
///
/// A type of its own rather than `impl Iterator for SqlRowStream`: a type that is
/// both a `Stream` and an `Iterator` makes `.next()` ambiguous wherever a stream
/// extension trait is in scope.
struct Rows(SqlRowStream);

impl Iterator for Rows {
    type Item = Result<SequencedEvent, CloudflareEventStoreError>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.advance()
    }
}

/// `advance` leaves the terminal state behind whenever it answers `None`.
impl FusedIterator for Rows {}

impl CloudflareEventStore {
    /// The events `query` selects, as an iterator.
    ///
    /// [`EventStore::read`](happenstance_core::EventStore::read) with the waiting taken off: the same events in the
    /// same order, from the same statements, a page at a time. Call it inside the
    /// object's own
    /// [`transactionSync`](https://developers.cloudflare.com/durable-objects/api/sqlite-storage-api/#transactionsync),
    /// whose callback is synchronous and so cannot await a stream. It sees events
    /// the same transaction appended.
    ///
    /// # Which events
    ///
    /// Those in the log when the first item is asked for, as for `read` (ES-11).
    /// An event appended while the iterator is half read is not in it. One
    /// appended between this call and the first item is, so take the first item,
    /// or [`collect`](Iterator::collect), before an append you do not want to see.
    ///
    /// **Finish with the iterator inside the callback.** It holds a page of
    /// events in memory. If the transaction rolls back, those may be events that
    /// never happened.
    ///
    /// # Errors
    ///
    /// A failure is an item, and the last one.
    /// [`CloudflareEventStoreError::Sql`] if a statement fails, and the variants
    /// `read` yields if a stored row cannot be read.
    ///
    /// # Examples
    ///
    /// A withdrawal decided from events read in the transaction that appends it.
    /// Nothing can come between the two, so the append needs no condition.
    ///
    /// ```no_run
    /// use happenstance_cloudflare::happenstance_core::{Event, Query, ReadOptions};
    /// use happenstance_cloudflare::worker::{self, State};
    /// use happenstance_cloudflare::{CloudflareEventStore, SqlStorage};
    ///
    /// fn failed(error: impl std::fmt::Display) -> worker::Error {
    ///     worker::Error::RustError(error.to_string())
    /// }
    ///
    /// fn withdraw(state: &State, account: &Query, event: Event) -> worker::Result<bool> {
    ///     let log = CloudflareEventStore::new(SqlStorage::from_state(state));
    ///     state.storage().transaction_sync(|| {
    ///         let mut left = 0_i64;
    ///         for found in log.read_sync(account, ReadOptions::new()) {
    ///             let found = found.map_err(failed)?;
    ///             left += match found.event.event_type().as_str() {
    ///                 "Deposited" => 1,
    ///                 _ => -1,
    ///             };
    ///         }
    ///         if left < 1 {
    ///             return Ok(false);
    ///         }
    ///         log.append_sync(&[event], None).map_err(failed)?;
    ///         Ok(true)
    ///     })
    /// }
    /// ```
    // `use<>`: the iterator owns its handle and its query, so it borrows neither
    // argument. Without it, edition 2024 captures both lifetimes, and a caller
    // could not build the query in the expression that reads it.
    //
    // Opaque, as `read`'s stream is. Naming the type later is not a breaking
    // change, and taking a name back would be.
    pub fn read_sync(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl FusedIterator<Item = Result<SequencedEvent, CloudflareEventStoreError>> + use<> {
        Rows(self.rows(query, options))
    }
}

#[cfg(all(test, target_arch = "wasm32"))]
mod tests;
