//! One page of a read, as SQL whose cost is the page and not the match.
//!
//! [`chunks`](super::chunks) answers *which positions match?*, which is the
//! append guard's question. A paged read asks a different one: **the next `limit`
//! matching positions in order**. Wrapping the first answer in a page's bounds
//! gives the right rows at the wrong price, because `position IN (<matched>)` is
//! uncorrelated: SQLite produces the whole matched set for every page, and a
//! full read costs the square of its result. That was #553, measured inside
//! `workerd`: four times the events read sixteen times the rows, on a platform
//! that bills by rows read. `happenstance-sqlite` had the same shape and calls
//! it finding I-3.
//!
//! So here the bounds go **into** each arm, and the limit onto the compound:
//!
//! ```sql
//! SELECT … FROM event WHERE position IN (
//!     <arm> UNION <arm> … ORDER BY position ASC LIMIT ?
//! ) ORDER BY position ASC
//! ```
//!
//! Every arm yields its positions in read order from an index, so SQLite merges
//! them and stops at the limit. The `IN` that remains is over one page. An arm
//! that has to search for its next row is kept from searching the whole log for
//! it on every page by [`Strides`].
//!
//! # Three things differ from the sibling's `page_statements`
//!
//! * **[`STAMPED`] is inside every arm.** A row a failed batch left behind is
//!   not an event. A limit applied before that filter returns a short page, and
//!   the stream reads a short page as the end of the result: the read would lose
//!   every event past it, silently. `happenstance-sqlite` has a real rollback
//!   and so no such rows.
//! * **The seed tag is picked by the statement.** An item of several tags walks
//!   one of them and tests the rest per row, so walking the common one costs the
//!   log. `happenstance-sqlite` keeps a `tag_cardinality` table to choose by;
//!   this schema has none, and adding one would be a format change. Each page
//!   instead looks [`SEED_PROBE`] rows ahead in each tag and walks the tag whose
//!   probe lands furthest away, which is the sparsest from here on.
//! * **Each type is limited on its own.** `event_type IN (…)` cannot be read in
//!   position order from `(event_type, position)`, so SQLite would either sort
//!   every match or scan the log. Taking the first `limit` of each type bounds
//!   the sort at `types × limit`.

use happenstance_core::Query;

use super::{Arm, TYPE_IN, partition};
use crate::event_store::{READ_COLUMNS, STAMPED};
use crate::namespace::Tables;
use crate::sql_storage::SqlValue;

/// How many rows ahead each tag of a multi-tag item is probed to find the
/// sparsest.
///
/// It is spent once per tag per page, so it is small beside a page of 128; and
/// it is more than one, because the distance to the *next* row says little about
/// how dense the ones after it are.
const SEED_PROBE: i64 = 16;

/// The part of the log one page may come from, and how much of it to take.
///
/// Both ends are inclusive and in **position order**, not read order: under
/// `backwards` the page cursor lowers `hi`. Resolving that is the caller's job,
/// because only it knows which of the ceiling, `from`, `to` and the cursor are
/// set. `lo > hi` is an empty window and matches nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Window {
    /// The lowest position the page may yield.
    pub(crate) lo: i64,
    /// The highest position the page may yield: never above the read's ceiling.
    pub(crate) hi: i64,
    /// How many events the page asks for.
    pub(crate) limit: i64,
    /// Whether the read runs newest first, and so which `limit` rows of the
    /// window are the page.
    pub(crate) backwards: bool,
}

impl Window {
    /// The `ORDER BY` direction of the read.
    const fn direction(self) -> &'static str {
        if self.backwards { "DESC" } else { "ASC" }
    }

    /// Pushes `lo` and `hi`, in the order every arm spells them.
    fn bind(self, bindings: &mut Vec<SqlValue>) {
        bindings.push(SqlValue::Integer(self.lo));
        bindings.push(SqlValue::Integer(self.hi));
    }

    /// The first `length` positions of the window in read order, and what is
    /// left after them.
    ///
    /// Positions are counted from 1, which is where events start. The rows a
    /// corrupt log holds below that are kept with whichever part reaches it, so
    /// that no length can step over them.
    const fn split(self, length: i64) -> (Self, Option<Self>) {
        let reach = length.saturating_sub(1);
        let lowest = if self.lo > 1 { self.lo } else { 1 };
        if self.backwards {
            let end = self.hi.saturating_sub(reach);
            if end <= lowest {
                return (self, None);
            }
            let rest = end.saturating_sub(1);
            (Self { lo: end, ..self }, Some(Self { hi: rest, ..self }))
        } else {
            let end = lowest.saturating_add(reach);
            if end >= self.hi {
                return (self, None);
            }
            let rest = end.saturating_add(1);
            (Self { hi: end, ..self }, Some(Self { lo: rest, ..self }))
        }
    }

    /// How many positions a page of this window covered, ending at `last`.
    const fn covered(self, last: i64) -> i64 {
        let distance = if self.backwards {
            self.hi.saturating_sub(last)
        } else {
            last.saturating_sub(if self.lo > 1 { self.lo } else { 1 })
        };
        distance.saturating_add(1)
    }
}

/// How far ahead a page looks before it settles for what it has found.
///
/// Merging needs the next row of **every** arm. An arm that tests the rows it
/// walks, a pair of tags or a tag with a type, may have to walk to the end of the
/// log to find that it has none, and beside an arm that keeps filling pages it
/// would do so once per page: the square of #553 again, by another road. So such
/// a query is read in strides. A stride that comes up short is followed by one
/// twice as long, and the next page starts from twice what this one covered, so
/// what an arm walks beyond the end of a page is bounded by what the read has
/// already got through.
///
/// A query that cannot waste a walk is not strided and keeps one plan a page:
/// one arm on its own stops at the limit, and an arm that tests nothing finds its
/// next row by a seek.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Strides {
    /// The least a page starts from.
    least: i64,
    /// What the next page starts from.
    next: i64,
}

/// The first stride, in pages. More than one, because a sparse read should not
/// take many strides to get going; few, because the first is a guess.
const FIRST_STRIDE_PAGES: i64 = 4;

impl Strides {
    /// The strides `query` needs, or `None` if one plan a page is enough.
    pub(crate) fn of(query: &Query, page_size: i64) -> Option<Self> {
        let items = query.items()?;
        let tests_its_rows = items.iter().any(|item| {
            matches!(
                item.tags().len() + usize::from(!item.types().is_empty()),
                2..
            )
        });
        if items.len() < 2 || !tests_its_rows {
            return None;
        }
        let least = page_size.saturating_mul(FIRST_STRIDE_PAGES).max(1);
        Some(Self { least, next: least })
    }

    /// The parts of `window` one page looks in, in read order, together the whole
    /// of it.
    pub(crate) fn windows(self, window: Window) -> impl Iterator<Item = Window> {
        let mut rest = Some(window);
        let mut length = self.next;
        core::iter::from_fn(move || {
            let (stride, after) = rest?.split(length);
            rest = after;
            length = length.saturating_mul(2);
            Some(stride)
        })
    }

    /// Learns from a page of `window` whose last row was at `last`.
    pub(crate) fn learn(&mut self, window: Window, last: i64) {
        self.next = window.covered(last).saturating_mul(2).max(self.least);
    }
}

/// The statements of one page, one per chunk of the query's items.
///
/// Each carries the whole window and the whole limit, which is what makes them
/// mergeable: the first `limit` of a union is within the union of the first
/// `limit` of its parts. The partition is [`chunks`](super::chunks)' own, on
/// both of `workerd`'s axes, priced by what these arms bind.
pub(crate) fn page_statements(
    tables: &Tables,
    query: &Query,
    max_arms: usize,
    max_parameters: usize,
    window: Window,
) -> Vec<(String, Vec<SqlValue>)> {
    let direction = window.direction();
    let Some(items) = query.items() else {
        // Every event: the page is a bounded walk of `event` itself, one row
        // read per event. An arm here would read each of them three times.
        let sql = format!(
            "SELECT {READ_COLUMNS} FROM {} \
             WHERE position >= ? AND position <= ? AND {STAMPED} \
             ORDER BY position {direction} LIMIT ?",
            tables.event
        );
        let mut bindings = Vec::new();
        window.bind(&mut bindings);
        bindings.push(SqlValue::Integer(window.limit));
        return vec![(sql, bindings)];
    };

    let arms: Vec<Arm<'_>> = items.iter().map(Arm::of).collect();
    let lengths = partition(
        &arms,
        max_arms.max(1),
        max_parameters.max(1),
        Arm::page_parameters,
    );
    let mut arms = arms.into_iter();
    lengths
        .into_iter()
        .map(|length| {
            let mut bindings = Vec::new();
            let matched = arms
                .by_ref()
                .take(length)
                .map(|arm| arm.render_page(tables, window, &mut bindings))
                .collect::<Vec<_>>()
                .join(" UNION ");
            bindings.push(SqlValue::Integer(window.limit));
            let sql = format!(
                "SELECT {READ_COLUMNS} FROM {} WHERE position IN \
                 ({matched} ORDER BY position {direction} LIMIT ?) \
                 ORDER BY position {direction}",
                tables.event
            );
            (sql, bindings)
        })
        .collect()
}

impl Arm<'_> {
    /// The bound parameters [`render_page`](Self::render_page) will push: 2 to 8.
    fn page_parameters(&self) -> usize {
        match self {
            Self::Everything => 2,
            Self::Tag { types: None, .. } => 3,
            Self::Types { .. } | Self::Tag { types: Some(_), .. } => 4,
            Self::Tags { types: None, .. } => 7,
            Self::Tags { types: Some(_), .. } => 8,
        }
    }

    /// The arm's SQL for one page, pushing its bindings in the order its `?`s
    /// occur. Yields stamped positions inside `window`, in read order; only
    /// [`Types`](Self::Types) stops at the limit by itself.
    fn render_page(self, tables: &Tables, window: Window, bindings: &mut Vec<SqlValue>) -> String {
        let Tables {
            event, event_tag, ..
        } = tables;
        let direction = window.direction();
        match self {
            Self::Everything => {
                window.bind(bindings);
                format!(
                    "SELECT position FROM {event} \
                     WHERE position >= ? AND position <= ? AND {STAMPED}"
                )
            }
            Self::Types { types } => {
                bindings.push(SqlValue::Text(types));
                window.bind(bindings);
                bindings.push(SqlValue::Integer(window.limit));
                // `CROSS JOIN` fixes the order: one bounded walk of
                // `(event_type, position)` per type, never one per event.
                format!(
                    "SELECT e.position AS position \
                     FROM json_each(?) AS t CROSS JOIN {event} AS e \
                     WHERE e.position IN (SELECT c.position FROM {event} AS c \
                     WHERE c.event_type = t.value \
                     AND c.position >= ? AND c.position <= ? AND c.{STAMPED} \
                     ORDER BY c.position {direction} LIMIT ?)"
                )
            }
            Self::Tag { tag, types } => {
                // The binding outlives the item the text was read from.
                bindings.push(SqlValue::Text(tag.to_owned()));
                seeded(tables, "?", types, window, bindings)
            }
            Self::Tags { tags, types, .. } => {
                // Bound twice: once to pick the seed from, once to test each of
                // the seed's rows against.
                bindings.push(SqlValue::Text(tags.clone()));
                window.bind(bindings);
                bindings.push(SqlValue::Integer(SEED_PROBE - 1));
                // A tag with fewer than SEED_PROBE rows left has no probe row,
                // and is the sparsest there is: it sorts first either way.
                let (absent, furthest) = if window.backwards {
                    ("0", "ASC")
                } else {
                    ("9223372036854775807", "DESC")
                };
                let seed = format!(
                    "(SELECT p.value FROM json_each(?) AS p ORDER BY coalesce(\
                     (SELECT s.position FROM {event_tag} AS s WHERE s.tag = p.value \
                     AND s.position >= ? AND s.position <= ? \
                     ORDER BY s.position {direction} LIMIT 1 OFFSET ?), {absent}) \
                     {furthest} LIMIT 1)"
                );
                let mut sql = seeded(tables, &seed, types, window, bindings);
                bindings.push(SqlValue::Text(tags));
                // No tag of the item is missing from the seed's event. Both
                // subqueries are correlated, so each is a point seek on the
                // `(tag, position)` key and stops at the first tag missing.
                sql.push_str(" AND NOT EXISTS (SELECT 1 FROM json_each(?) AS r WHERE NOT EXISTS (SELECT 1 FROM ");
                sql.push_str(event_tag);
                sql.push_str(" AS m WHERE m.tag = r.value AND m.position = seed.position))");
                sql
            }
        }
    }
}

/// A walk of one tag's rows in the window, `tag` being the expression naming it.
///
/// The alias is load-bearing: a correlated test spelled against a bare
/// `position` would bind to its own table and always hold.
fn seeded(
    tables: &Tables,
    tag: &str,
    types: Option<String>,
    window: Window,
    bindings: &mut Vec<SqlValue>,
) -> String {
    window.bind(bindings);
    let mut sql = format!(
        "SELECT seed.position AS position FROM {} AS seed \
         WHERE seed.tag = {tag} AND seed.position >= ? AND seed.position <= ?",
        tables.event_tag
    );
    if let Some(types) = types {
        bindings.push(SqlValue::Text(types));
        sql.push_str(" AND seed.");
        sql.push_str(TYPE_IN);
    }
    // Last, because it is the one test that reads another table.
    sql + &format!(
        " AND EXISTS (SELECT 1 FROM {} AS e WHERE e.position = seed.position AND e.{STAMPED})",
        tables.event
    )
}

/// The host half: what a statement binds, and that it fits `workerd`'s walls.
/// What it *reads* is a planner's choice, so it is asserted where there is a
/// planner: `event_store/tests/paging.rs` over the shim, and
/// `harness/workerd/test/read-cost.test.ts` over the runtime that bills for it.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
