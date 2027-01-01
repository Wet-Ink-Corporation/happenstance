//! The adapter half of the week-long run on one deployed object (#559,
//! ADR-0133): append a batch, read a page back, count a whole read.
//!
//! Nothing here decides whether an answer is right. The runner (`soak/`) sends
//! every payload as text, keeps its own ledger of what was acknowledged, and
//! compares the log with it, so a mistake in this module cannot agree with
//! itself.
//!
//! The one rule held here is the ceiling: [`append`] refuses to grow the log
//! past [`MAX_POSITION`], whatever the runner asks for. At the 8 rows an event
//! that `test/write-cost.test.ts` bounds, that is under 2.6 million rows
//! written, and it holds even if the runner loses its ledger.

use core::future::poll_fn;
use core::num::NonZeroU64;
use core::pin::pin;

use futures_core::Stream;
use happenstance_cloudflare::CloudflareEventStore;
use happenstance_core::{
    AppendCondition, AppendError, Event, EventStore, Query, QueryItem, ReadOptions,
    SequencePosition, Tag, Tags,
};

use crate::read_cost::CostError;

/// The highest position an append may start from: the run's 300,000 events, and
/// room for the last batch and for gaps.
pub const MAX_POSITION: u64 = 320_000;

/// The most events one page answers.
pub const MAX_PAGE: usize = 5_000;

/// One append, borrowed from the request that asked for it.
#[derive(Debug)]
pub struct Batch<'a> {
    /// The type every event in it has.
    pub event_type: &'a str,
    /// The tags every event in it carries.
    pub tags: Tags,
    /// One payload to a line, in order.
    pub payloads: &'a str,
    /// What must not have happened since.
    pub guard: Option<Guard>,
}

/// "Nothing with this tag after this position."
#[derive(Debug)]
pub struct Guard {
    /// The tag the guard watches.
    pub tag: Tag,
    /// The newest position the caller saw, or `None` for a tag it never saw.
    pub after: Option<SequencePosition>,
}

/// What became of an append.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Appended {
    /// It landed, and its last event is here.
    Landed(SequencePosition),
    /// Its guard refused it.
    Violated,
    /// The log is at [`MAX_POSITION`], so nothing was sent to the store.
    Full,
}

/// Which events a page holds.
#[derive(Debug)]
pub struct Window {
    /// Only events with this tag, or every event.
    pub tag: Option<Tag>,
    /// Where it starts and which way it goes.
    pub order: Order,
    /// The most events wanted. [`MAX_PAGE`] is the most answered.
    pub limit: usize,
}

/// An enum and not two fields, because a newest-first page that starts after a
/// position means nothing here, and this way it cannot be asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// Oldest first.
    Forwards {
        /// Only events after this position, or from the start.
        after: Option<SequencePosition>,
    },
    /// Newest first, from the end.
    Backwards,
}

/// Appends `batch`, unless the log is already at [`MAX_POSITION`].
///
/// # Errors
///
/// [`CostError`] if an event is invalid, or the store failed for a reason
/// other than the guard.
pub async fn append(store: &CloudflareEventStore, batch: Batch<'_>) -> Result<Appended, CostError> {
    let head = store.head().await.map_err(CostError::Read)?;
    if is_full(head) {
        return Ok(Appended::Full);
    }
    let events = batch
        .payloads
        .lines()
        .map(|payload| {
            // Each event owns its tags, so the copy is the data and not a
            // way round a borrow.
            Event::new(batch.event_type, payload.as_bytes().to_vec())
                .map(|event| event.with_tags(batch.tags.clone()))
                .map_err(CostError::Event)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let condition = batch
        .guard
        .map(|guard| {
            query(Some(guard.tag))
                .map(|watched| AppendCondition::new(watched).after_every_guard_opt(guard.after))
        })
        .transpose()?;
    match store.append(&events, condition.as_ref()).await {
        Ok(last) => Ok(Appended::Landed(last)),
        Err(AppendError::ConditionViolated(_)) => Ok(Appended::Violated),
        Err(err) => Err(CostError::Append(err)),
    }
}

/// Whether an append may no longer start from `head`.
fn is_full(head: Option<SequencePosition>) -> bool {
    head.is_some_and(|head| head.get() >= MAX_POSITION)
}

/// One page of the log: `position`, type, tags and payload, tab-separated, an
/// event to a line. The tags are in the store's own order, joined by commas.
///
/// # Errors
///
/// [`CostError`] if the query could not be built or the read failed.
pub async fn page(store: &CloudflareEventStore, window: Window) -> Result<String, CostError> {
    let query = query(window.tag)?;
    let options = ReadOptions::new().limit(window.limit.min(MAX_PAGE));
    let options = match window.order {
        Order::Forwards { after: None } => options,
        Order::Forwards { after: Some(after) } => {
            // `after` is the last position the caller holds, and `from` is
            // inclusive. Nothing comes after the last position there is.
            let Some(next) = after.next() else {
                return Ok(String::new());
            };
            options.from(next)
        }
        Order::Backwards => options.backwards(),
    };
    let mut lines = String::new();
    let mut stream = pin!(store.read(&query, options));
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        let read = item.map_err(CostError::Read)?;
        let tags: Vec<String> = read.event.tags().iter().map(ToString::to_string).collect();
        // A payload that is no longer UTF-8 reads back as a different one, and
        // the runner reports it.
        let data = String::from_utf8_lossy(read.event.data());
        let line = [
            read.position.to_string(),
            read.event.event_type().to_string(),
            tags.join(","),
            data.into_owned(),
        ];
        lines.push_str(&line.join("\t"));
        lines.push('\n');
    }
    Ok(lines)
}

/// Reads everything `tag` selects, in one read, and answers how many events.
///
/// # Errors
///
/// [`CostError`] if the query could not be built or the read failed.
pub async fn count(store: &CloudflareEventStore, tag: Option<Tag>) -> Result<usize, CostError> {
    let query = query(tag)?;
    let mut stream = pin!(store.read(&query, ReadOptions::new()));
    let mut events: usize = 0;
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        item.map_err(CostError::Read)?;
        events = events.saturating_add(1);
    }
    Ok(events)
}

fn query(tag: Option<Tag>) -> Result<Query, CostError> {
    let Some(tag) = tag else {
        return Ok(Query::all());
    };
    let item = QueryItem::tagged([tag].into_iter().collect()).map_err(CostError::Query)?;
    Query::from_items([item]).map_err(CostError::Query)
}

/// The position `text` names, or `None` if it is not one.
#[must_use]
pub fn position(text: &str) -> Option<SequencePosition> {
    text.parse::<NonZeroU64>()
        .ok()
        .and_then(|value| SequencePosition::new(value.get()))
}

#[cfg(test)]
mod tests {
    use happenstance_core::SequencePosition;

    use super::{MAX_POSITION, is_full, position};

    #[test]
    fn an_append_stops_at_the_ceiling_and_not_before_it() {
        assert!(!is_full(None));
        assert!(!is_full(SequencePosition::new(MAX_POSITION - 1)));
        assert!(is_full(SequencePosition::new(MAX_POSITION)));
    }

    #[test]
    fn zero_and_words_are_not_positions() {
        assert_eq!(position("7"), SequencePosition::new(7));
        assert_eq!(position("0"), None);
        assert_eq!(position("seven"), None);
    }
}
