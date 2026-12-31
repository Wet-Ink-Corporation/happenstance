//! What a read and an append guard cost in rows, and a batch in statements, for
//! `worker.mjs` to meter (#553, #554, #563).
//!
//! A Durable Object bills by rows read, and every cursor it hands out counts
//! them. The adapter's own surface has no way to ask for that count, so the
//! metering is JavaScript's: `worker.mjs` wraps `sql.exec`, runs one route
//! below through the ordinary adapter, and adds up `rowsRead` over the cursors
//! the adapter opened. This module is only the adapter half: which query, in
//! which direction, behind which boundary.
//!
//! The log is seeded by `worker.mjs` in SQL, because a log long enough to tell
//! linear from quadratic takes far longer to append than to read.
//! [`Shape`]'s documentation is the contract between the two.

use core::fmt;
use core::future::poll_fn;
use core::pin::pin;
use core::str::FromStr;

use futures_core::Stream;
use happenstance_cloudflare::{CloudflareEventStore, CloudflareEventStoreError};
use happenstance_core::{
    AppendCondition, AppendError, Event, EventStore, InvalidEventType, InvalidQuery, InvalidTag,
    Query, QueryItem, ReadOptions, SequencePosition, Tag, Tags,
};

/// One query, named for the statement shape it makes the adapter render.
///
/// The seeded log carries, at every position *p*: the tag `a:all` and the type
/// `Odd` or `Even`; at even positions also `b:half`; and at every thousandth
/// also `z:rare`, with the type `Rare` in place of `Even`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// `Query::all`.
    All,
    /// One type, on half the log.
    OneType,
    /// Two types, on nearly all of it.
    TwoTypes,
    /// One type, on a thousandth of it.
    RareType,
    /// One tag, on every event.
    OneTag,
    /// One tag and one type.
    TaggedType,
    /// Two tags, both common.
    TwoTags,
    /// Two tags, the common one sorting first and the rare one deciding.
    RareTag,
    /// Two items, whose arms overlap.
    TwoItems,
    /// Two items: one that never matches, though both its tag and its type are
    /// common, beside one that always does. The first must search for its next
    /// row, and there is none.
    BarrenItem,
    /// Six items, and so two statements a page: five that match everything
    /// between them, and in the other statement the one that never matches.
    BarrenChunk,
}

/// No shape has this name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownShape(String);

impl fmt::Display for UnknownShape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "no query shape {}", self.0)
    }
}

impl core::error::Error for UnknownShape {}

impl FromStr for Shape {
    type Err = UnknownShape;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match name {
            "all" => Ok(Self::All),
            "one-type" => Ok(Self::OneType),
            "two-types" => Ok(Self::TwoTypes),
            "rare-type" => Ok(Self::RareType),
            "one-tag" => Ok(Self::OneTag),
            "tagged-type" => Ok(Self::TaggedType),
            "two-tags" => Ok(Self::TwoTags),
            "rare-tag" => Ok(Self::RareTag),
            "two-items" => Ok(Self::TwoItems),
            "barren-item" => Ok(Self::BarrenItem),
            "barren-chunk" => Ok(Self::BarrenChunk),
            other => Err(UnknownShape(other.to_owned())),
        }
    }
}

/// Why a cost could not be taken.
#[derive(Debug)]
pub enum CostError {
    /// The harness's own tag was refused.
    Tag(InvalidTag),
    /// The harness's own query was refused.
    Query(InvalidQuery),
    /// The harness's own event was refused.
    Event(InvalidEventType),
    /// The adapter failed a read.
    Read(CloudflareEventStoreError),
    /// The adapter failed an append for a reason other than its condition.
    Append(AppendError<CloudflareEventStoreError>),
}

impl fmt::Display for CostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tag(err) => write!(f, "the harness's tag: {err}"),
            Self::Query(err) => write!(f, "the harness's query: {err}"),
            Self::Event(err) => write!(f, "the harness's event: {err}"),
            Self::Read(err) => write!(f, "the read: {err}"),
            Self::Append(err) => write!(f, "the append: {err}"),
        }
    }
}

impl core::error::Error for CostError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Tag(err) => Some(err),
            Self::Query(err) => Some(err),
            Self::Event(err) => Some(err),
            Self::Read(err) => Some(err),
            Self::Append(err) => Some(err),
        }
    }
}

impl Shape {
    /// The query itself.
    fn query(self) -> Result<Query, CostError> {
        let items = match self {
            Self::All => return Ok(Query::all()),
            Self::OneType => vec![item(&["Odd"], &[])?],
            Self::TwoTypes => vec![item(&["Even", "Odd"], &[])?],
            Self::RareType => vec![item(&["Rare"], &[])?],
            Self::OneTag => vec![item(&[], &["a:all"])?],
            Self::TaggedType => vec![item(&["Odd"], &["a:all"])?],
            Self::TwoTags => vec![item(&[], &["a:all", "b:half"])?],
            Self::RareTag => vec![item(&[], &["a:all", "z:rare"])?],
            Self::TwoItems => vec![item(&["Odd"], &[])?, item(&[], &["a:all"])?],
            // `b:half` is on even positions only, so it never meets `Odd`.
            Self::BarrenItem => vec![item(&["Odd"], &["b:half"])?, item(&[], &["a:all"])?],
            Self::BarrenChunk => vec![
                item(&["Odd"], &[])?,
                item(&["Even"], &[])?,
                item(&["Rare"], &[])?,
                item(&[], &["a:all"])?,
                item(&[], &["z:rare"])?,
                item(&["Odd"], &["b:half"])?,
            ],
        };
        Query::from_items(items).map_err(CostError::Query)
    }
}

fn item(types: &[&str], tags: &[&str]) -> Result<QueryItem, CostError> {
    let tags: Tags = tags
        .iter()
        .map(|tag| Tag::new(*tag))
        .collect::<Result<_, _>>()
        .map_err(CostError::Tag)?;
    QueryItem::new(types.iter().copied(), tags).map_err(CostError::Query)
}

/// Reads the whole of `shape`'s result and answers how many events it held.
///
/// # Errors
///
/// [`CostError`] if the query could not be built or the read failed.
pub async fn read(
    store: &CloudflareEventStore,
    shape: Shape,
    backwards: bool,
) -> Result<usize, CostError> {
    let query = shape.query()?;
    let options = if backwards {
        ReadOptions::new().backwards()
    } else {
        ReadOptions::new()
    };
    let mut stream = pin!(store.read(&query, options));
    let mut events: usize = 0;
    while let Some(item) = poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        item.map_err(CostError::Read)?;
        events = events.saturating_add(1);
    }
    Ok(events)
}

/// Appends one event guarded by `shape` above `after`, and answers whether it
/// landed. A violated condition is an answer here, not an error: it is the case
/// where the guard's own statements are all the append issues.
///
/// # Errors
///
/// [`CostError`] if the append failed for any other reason.
pub async fn guarded_append(
    store: &CloudflareEventStore,
    shape: Shape,
    after: Option<SequencePosition>,
) -> Result<bool, CostError> {
    let condition = AppendCondition::new(shape.query()?);
    let condition = match after {
        Some(after) => condition.after_every_guard(after),
        None => condition,
    };
    let event = Event::new("Guarded", &b"cost"[..]).map_err(CostError::Event)?;
    match store.append(&[event], Some(&condition)).await {
        Ok(_) => Ok(true),
        Err(AppendError::ConditionViolated(_)) => Ok(false),
        Err(err) => Err(CostError::Append(err)),
    }
}

/// Appends `events` events in one call, each carrying its own `tags` tags and
/// 100 bytes of data (#563).
///
/// # Errors
///
/// [`CostError`] if an event could not be built or the append failed.
pub async fn append_batch(
    store: &CloudflareEventStore,
    events: usize,
    tags: usize,
) -> Result<(), CostError> {
    let batch = (0..events)
        .map(|event| {
            let tags: Tags = (0..tags)
                .map(|tag| Tag::new(format!("t{tag}:{event}")))
                .collect::<Result<_, _>>()
                .map_err(CostError::Tag)?;
            Event::new("Written", &[b'x'; 100][..])
                .map(|event| event.with_tags(tags))
                .map_err(CostError::Event)
        })
        .collect::<Result<Vec<_>, _>>()?;
    store
        .append(&batch, None)
        .await
        .map(|_| ())
        .map_err(CostError::Append)
}

#[cfg(test)]
mod tests {
    use super::{Shape, UnknownShape};

    #[test]
    fn every_shape_builds_its_query() {
        for name in [
            "all",
            "one-type",
            "two-types",
            "rare-type",
            "one-tag",
            "tagged-type",
            "two-tags",
            "rare-tag",
            "two-items",
            "barren-item",
            "barren-chunk",
        ] {
            let shape: Shape = name.parse().expect("a listed shape");
            shape.query().expect("the shape's query is valid");
        }
    }

    #[test]
    fn an_unknown_shape_is_refused_by_name() {
        assert_eq!(
            "no-such".parse::<Shape>(),
            Err(UnknownShape("no-such".to_owned()))
        );
    }
}
