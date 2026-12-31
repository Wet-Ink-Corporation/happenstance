//! The read, one page at a time.

use std::pin::Pin;
use std::task::{Context, Poll};
use std::vec;

use futures_core::Stream;
use happenstance_core::{Query, ReadOptions, SequencePosition, SequencedEvent};
use rusqlite::Connection;

use super::{BrowserEventStore, check_lowest};
use crate::error::BrowserEventStoreError;
use crate::query_sql::{self, Direction, TagCounts, Window};
use crate::row;

/// The most rows one page holds.
const PAGE_ROWS: usize = 512;

/// The most payload one statement adds to a page, in bytes, give or take one
/// event. A page of the largest events would otherwise be half a gigabyte, in a
/// browser tab. A query needs one statement for every 400 of its items, so only
/// a very large one holds more than this.
const PAGE_BYTES: usize = 8 * BrowserEventStore::MAX_EVENT_DATA_LEN;

/// A stream over the matching events.
///
/// It fetches a page when the last one is used up, and holds no statement and
/// no borrow of the connection in between, so appends go ahead while it is
/// open. What it returns is settled by the first poll: it notes the highest
/// position then, and never goes past it.
#[derive(Debug)]
pub(super) struct Pages {
    store: BrowserEventStore,
    query: Query,
    direction: Direction,
    limit: Option<usize>,
    asked: Asked,
    progress: Progress,
    rows: vec::IntoIter<SequencedEvent>,
}

/// The range the caller asked for. Either end may be open.
#[derive(Debug, Clone, Copy)]
struct Asked {
    lo: Option<SequencePosition>,
    hi: Option<SequencePosition>,
}

#[derive(Debug, Clone, Copy)]
enum Progress {
    /// Nothing has been read, and the highest position is not known.
    NotStarted,
    /// What is left to read.
    Left(Window),
    /// The last page has been fetched, or a page failed.
    Finished,
}

impl Pages {
    pub(super) fn new(store: BrowserEventStore, query: Query, options: ReadOptions) -> Self {
        let (direction, asked) = if options.backwards {
            (
                Direction::Backwards,
                Asked {
                    lo: options.to,
                    hi: options.from,
                },
            )
        } else {
            (
                Direction::Forwards,
                Asked {
                    lo: options.from,
                    hi: options.to,
                },
            )
        };
        Self {
            store,
            query,
            direction,
            limit: options.limit,
            asked,
            progress: Progress::NotStarted,
            rows: Vec::new().into_iter(),
        }
    }

    /// Fetches the next page, or answers `None` at the end.
    fn next_page(&mut self) -> Result<Option<Vec<SequencedEvent>>, BrowserEventStoreError> {
        // Put back only by a page that worked, so a failed read stays ended.
        let progress = std::mem::replace(&mut self.progress, Progress::Finished);
        let budget = self.limit.unwrap_or(PAGE_ROWS).min(PAGE_ROWS);
        if budget == 0 {
            return Ok(None);
        }
        let (query, direction, asked) = (&self.query, self.direction, self.asked);
        let read = self.store.with(|connection| {
            let window = match progress {
                Progress::NotStarted => starting_window(connection, asked)?,
                Progress::Left(window) => Some(window),
                Progress::Finished => None,
            };
            let Some(window) = window.filter(|window| window.lo <= window.hi) else {
                return Ok(None);
            };
            let page = fetch(connection, query, direction, window, budget)?;
            Ok(Some((window, page)))
        })?;
        let Some((window, page)) = read else {
            return Ok(None);
        };
        if let Some(limit) = &mut self.limit {
            *limit = limit.saturating_sub(page.rows.len());
        }
        if let (true, Some(last)) = (page.more, page.rows.last()) {
            let last = row::stored(last.position);
            self.progress = Progress::Left(match direction {
                Direction::Forwards => Window {
                    lo: last.saturating_add(1),
                    ..window
                },
                Direction::Backwards => Window {
                    hi: last.saturating_sub(1),
                    ..window
                },
            });
        }
        Ok(Some(page.rows))
    }
}

/// What the caller asked for, cut off at the highest position there is now.
/// `None` for an empty log.
fn starting_window(
    connection: &Connection,
    asked: Asked,
) -> Result<Option<Window>, BrowserEventStoreError> {
    check_lowest(connection)?;
    let head: Option<i64> =
        connection.query_row("SELECT max(position) FROM event", [], |row| row.get(0))?;
    let head = head.map(row::position).transpose()?.map(row::stored);
    Ok(head.map(|head| Window {
        lo: asked.lo.map_or(1, row::stored),
        hi: asked.hi.map_or(head, |hi| row::stored(hi).min(head)),
    }))
}

struct Page {
    rows: Vec<SequencedEvent>,
    /// Whether there may be another after it.
    more: bool,
}

/// Reads up to `budget` rows, or fewer if they reach [`PAGE_BYTES`].
fn fetch(
    connection: &Connection,
    query: &Query,
    direction: Direction,
    window: Window,
    budget: usize,
) -> Result<Page, BrowserEventStoreError> {
    let counts = TagCounts::read_for(connection, query)?;
    let limit = i64::try_from(budget).unwrap_or(i64::MAX);
    let mut rows = Vec::new();
    // Each statement returns its own matches in order. Where one is cut short,
    // it may hold more matches from there on, so nothing past the shortest cut
    // can be handed out yet.
    let mut keep = budget;
    for statement in query_sql::pages(query, &counts, window, direction, limit, row::COLUMNS) {
        let mut statement_rows = 0;
        let mut bytes = 0;
        let mut prepared = connection.prepare(&statement.sql)?;
        let mut found = prepared.query(rusqlite::params_from_iter(statement.params))?;
        while let Some(row) = found.next()? {
            let event = row::to_event(row)?;
            bytes += event.event.data().len();
            if let Some(metadata) = event.event.metadata() {
                bytes += metadata.len();
            }
            rows.push(event);
            statement_rows += 1;
            if bytes >= PAGE_BYTES {
                keep = keep.min(statement_rows);
                break;
            }
        }
    }
    match direction {
        Direction::Forwards => rows.sort_by_key(|event| event.position),
        Direction::Backwards => rows.sort_by_key(|event| core::cmp::Reverse(event.position)),
    }
    rows.dedup_by_key(|event| event.position);
    let more = rows.len() >= keep;
    rows.truncate(keep);
    Ok(Page { rows, more })
}

impl Stream for Pages {
    type Item = Result<SequencedEvent, BrowserEventStoreError>;

    fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        // SQLite answers at once, so this never waits and needs no waker.
        let this = Pin::into_inner(self);
        loop {
            if let Some(event) = this.rows.next() {
                return Poll::Ready(Some(Ok(event)));
            }
            match this.next_page() {
                Ok(Some(rows)) => this.rows = rows.into_iter(),
                Ok(None) => return Poll::Ready(None),
                Err(error) => return Poll::Ready(Some(Err(error))),
            }
        }
    }
}
