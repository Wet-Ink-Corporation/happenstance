//! The query record: which query a projection's name was last run with.
//!
//! PS-25 gives each query its own checkpoint, so a projection whose query
//! changed finds none and would replay the log onto the rows the old query
//! built. The name's own record is what tells that apart from a first run:
//! a third id, `name#query`, with no digest in it, whose position is a
//! 63-bit mark of the query. The port is unchanged (ADR-0063), and so are
//! PS-25's id and its goldens.

use core::fmt;

use happenstance_core::{Query, SequencePosition};

use super::{encode_query, fnv1a64};

/// A 63-bit fingerprint of a projection's query, as the runner records it.
///
/// It is the digest in [`checkpoint_id`](crate::checkpoint_id), shifted right
/// by one so that every SQL adapter in this workspace stores it exactly, as a
/// [`SourceMark`](crate::SourceMark) is. A digest of zero or one becomes one,
/// because a position is never zero. Two different queries share a mark with
/// odds of about one in 2^63.
///
/// The field is private and there is no constructor: a mark is read out of a
/// [`ProjectionError::QueryChanged`](crate::ProjectionError::QueryChanged).
/// It says whether two queries are the same one, and cannot be turned back
/// into a query.
///
/// # What is promised
///
/// The function is a promise, as [`checkpoint_id`](crate::checkpoint_id)'s
/// digest is: changing it changes every recorded mark, and every view would
/// refuse its own query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ViewQueryMark(SequencePosition);

impl ViewQueryMark {
    /// The mark of `query`. Total: every query has one.
    pub(crate) fn of(query: &Query) -> Self {
        let bits = fnv1a64(&encode_query(query)) >> 1;
        Self(SequencePosition::new(bits).unwrap_or(SequencePosition::FIRST))
    }

    /// The mark a record holds, whatever wrote it.
    pub(super) const fn recorded(position: SequencePosition) -> Self {
        Self(position)
    }

    /// The position the record is committed at.
    pub(super) const fn position(self) -> SequencePosition {
        self.0
    }

    /// The mark as a number, in `1..=i64::MAX`.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

impl fmt::Display for ViewQueryMark {
    /// Sixteen lowercase hex digits, zero-padded, as a checkpoint id's digest.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.get())
    }
}
