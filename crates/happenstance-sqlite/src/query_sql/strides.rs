//! How far ahead one page of a read looks at a time (#647).
//!
//! [`page_statements`](super::page_statements) lets SQLite merge a query's arms
//! and stop when the page is full. Merging needs the next row of **every** arm,
//! and two kinds of item cannot give theirs cheaply:
//!
//! * One that tests the rows it walks, a tag with a type or several tags, may
//!   have to walk to the end of the log to find that it has none.
//! * One of several types has no index in position order, so SQLite sorts every
//!   match the item has left before it yields the first.
//!
//! Alone, neither costs more than the read. Beside an item that keeps filling
//! pages, each is paid again on every page, and the read costs the square of its
//! result. So such a query is read a stride at a time once its first page has
//! come back full, and the walk or the sort is over a stride and not over the
//! rest of the log.
//!
//! The first page of a read with no limit is not strided. Its window may be the
//! whole log, but it is paid for once, and it leaves the ordinary case alone: a
//! decision model's query is of exactly this shape, and answers in one page and
//! one plan.
//!
//! A read with a limit is strided from its first page. Its caller may well be
//! catching up in batches, each a new read that resumes where the last one
//! stopped, and then the first page is the one paid again and again.

use happenstance_core::Query;

use super::Window;

/// How many positions a read with a limit looks at first: two pages' worth, so
/// that a dense log fills its first page from one stride. A sparse one costs
/// another short statement for each doubling.
const FIRST_LIMITED_STRIDE: i64 = 1_024;

/// The strides of one read, carried from page to page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Strides {
    /// How many positions the next page looks at first; `None` for all of them,
    /// before a page has said how far apart the matches are.
    next: Option<i64>,
}

impl Strides {
    /// The strides a read of `query` up to `limit` needs, or `None` if a page of
    /// it can never waste a walk.
    pub(crate) fn of(query: &Query, limit: Option<usize>) -> Option<Self> {
        let items = query.items()?;
        // Two tags, two types, or one of each: anything an index cannot answer
        // in position order by itself.
        let wasteful = items
            .iter()
            .any(|item| item.tags().len() + item.types().len() > 1);
        (items.len() > 1 && wasteful).then_some(Self {
            next: limit.map(|_| FIRST_LIMITED_STRIDE),
        })
    }

    /// The parts of `window` one page looks in, in read order: together all of
    /// it, each twice as long as the one before. A read without strides looks at
    /// the whole of it.
    pub(crate) fn windows_of(
        strides: Option<Self>,
        window: Window,
    ) -> impl Iterator<Item = Window> {
        let mut rest = Some(window);
        let mut length = strides.and_then(|strides| strides.next);
        std::iter::from_fn(move || {
            let whole = rest?;
            let (stride, after) = match length {
                None => (whole, None),
                Some(length) => split(whole, length),
            };
            rest = after;
            length = length.map(|length| length.saturating_mul(2));
            Some(stride)
        })
    }

    /// Learns from a page of `window` whose last row was at `last`: the next one
    /// starts from twice what this one covered.
    ///
    /// What a page walks beyond its own last row is therefore at most twice what
    /// the read had already covered, which is what keeps the total in line with
    /// the log however the matches are spread.
    pub(crate) fn learn(&mut self, window: Window, last: i64) {
        let distance = if window.backwards {
            window.hi.saturating_sub(last)
        } else {
            last.saturating_sub(window.lo)
        };
        let covered = distance.saturating_add(1).max(1);
        self.next = Some(covered.saturating_mul(2));
    }
}

/// The first `length` positions of `window` in read order, and what is left.
fn split(window: Window, length: i64) -> (Window, Option<Window>) {
    let reach = length.saturating_sub(1);
    if window.backwards {
        let end = window.hi.saturating_sub(reach);
        if end <= window.lo {
            return (window, None);
        }
        let rest = Window {
            hi: end.saturating_sub(1),
            ..window
        };
        (Window { lo: end, ..window }, Some(rest))
    } else {
        let end = window.lo.saturating_add(reach);
        if end >= window.hi {
            return (window, None);
        }
        let rest = Window {
            lo: end.saturating_add(1),
            ..window
        };
        (Window { hi: end, ..window }, Some(rest))
    }
}

#[cfg(test)]
mod tests;
