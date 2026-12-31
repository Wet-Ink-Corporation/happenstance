//! Whether an event an ingest skipped is the event the file holds (SY-42,
//! ADR-0124, #572).
//!
//! `write_batch`'s insert decides a skip by identity alone (VT-8). An identity
//! can name two events, when a file goes back past events it has synced and
//! then appends, so each skip is followed by one read of the row it met. The
//! read runs in the ingest's own `BEGIN IMMEDIATE` transaction, so the row is
//! the one the insert met, and it sees rows the same call wrote.
//!
//! The comparison is SQL's rather than Rust's: every value is already in hand
//! for the insert, so nothing is read back into this process or decoded.

use std::collections::BTreeSet;

use happenstance_core::EventId;
use rusqlite::{Connection, Statement};

use super::{NewRow, Origin};

/// Whether the row held under an origin pair has exactly the values bound.
///
/// `IS` for the metadata and `=` for the rest: metadata is the one nullable
/// column, and `NULL = NULL` is not true. The tags compare as their canonical
/// encoding, which is one string of bytes per tag set. The origin pair is the
/// `UNIQUE` index's whole key, so this seeks one row
/// (`the_comparison_seeks_the_origin_index`).
pub(super) const HOLDS_THE_SAME_SQL: &str = "SELECT EXISTS (SELECT 1 FROM event \
     WHERE origin_store = ? AND origin_position = ? AND event_type = ? AND data = ? \
     AND metadata IS ? AND tags = ? AND recorded_at = ?)";

/// The skips of one batch, compared as they happen, and the identities whose
/// content differed.
///
/// The statement is prepared at the first skip and reused, so an append, which
/// skips nothing, never prepares it.
pub(super) struct Skips<'c> {
    connection: &'c Connection,
    statement: Option<Statement<'c>>,
    diverged: BTreeSet<EventId>,
}

impl<'c> Skips<'c> {
    /// No skips yet, over `connection` inside the caller's transaction.
    pub(super) const fn new(connection: &'c Connection) -> Self {
        Self {
            connection,
            statement: None,
            diverged: BTreeSet::new(),
        }
    }

    /// Compares `row`, which the insert just skipped, with the row held under
    /// its identity.
    ///
    /// `origin_position` and `tags` are the values the insert bound for it.
    /// A local row is never skipped, and is not compared.
    ///
    /// # Errors
    ///
    /// The driver failed.
    pub(super) fn compare(
        &mut self,
        row: &NewRow<'_>,
        origin_position: Option<i64>,
        tags: &[u8],
    ) -> rusqlite::Result<()> {
        let Origin::Foreign { id, recorded_at } = row.origin else {
            return Ok(());
        };
        let statement = match &mut self.statement {
            Some(statement) => statement,
            empty => empty.insert(self.connection.prepare(HOLDS_THE_SAME_SQL)?),
        };
        let same: bool = statement.query_row(
            rusqlite::params![
                &id.store().to_bytes()[..],
                origin_position,
                row.event.event_type().as_str(),
                &row.event.data()[..],
                row.event.metadata().map(|metadata| &metadata[..]),
                tags,
                recorded_at.as_millis(),
            ],
            |answer| answer.get(0),
        )?;
        if !same {
            self.diverged.insert(id);
        }
        Ok(())
    }

    /// The identities skipped with different content.
    pub(super) fn into_diverged(self) -> BTreeSet<EventId> {
        self.diverged
    }
}
