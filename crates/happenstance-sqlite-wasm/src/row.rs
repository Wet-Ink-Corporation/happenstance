//! One `event` row, as a [`SequencedEvent`], and the encoding of its tags.

use happenstance_core::{
    Event, EventId, RecordedAt, SequencePosition, SequencedEvent, StoreId, Tag, Tags,
};

use crate::error::BrowserEventStoreError;

/// The columns [`to_event`] reads, in the order it reads them.
pub(crate) const COLUMNS: &str = "position, event_type, data, metadata, tags, \
                                  origin_store, origin_position, recorded_at";

/// Separates the tags in their column, and stands before the first and after
/// the last. A tag cannot contain a control character, so it cannot hold one.
const UNIT: char = '\u{1f}';

/// The tags as their column holds them.
pub(crate) fn encode_tags(tags: &Tags) -> Vec<u8> {
    let mut out = String::from(UNIT);
    for tag in tags {
        out.push_str(tag.as_str());
        out.push(UNIT);
    }
    out.into_bytes()
}

fn decode_tags(stored: &[u8]) -> Result<Tags, BrowserEventStoreError> {
    let text = core::str::from_utf8(stored).map_err(|_| BrowserEventStoreError::CorruptTags)?;
    text.split(UNIT)
        .filter(|tag| !tag.is_empty())
        .map(|tag| Ok(Tag::new(tag)?))
        .collect::<Result<Vec<Tag>, _>>()
        .map(|tags| tags.into_iter().collect())
}

/// Reads a row that selected [`COLUMNS`].
///
/// # Errors
///
/// SQLite failed, or the row holds something this store never writes.
pub(crate) fn to_event(row: &rusqlite::Row<'_>) -> Result<SequencedEvent, BrowserEventStoreError> {
    let position = position(row.get(0)?)?;
    let event_type: String = row.get(1)?;
    let data: Vec<u8> = row.get(2)?;
    let metadata: Option<Vec<u8>> = row.get(3)?;
    let tags: Vec<u8> = row.get(4)?;
    let origin_store: Option<Vec<u8>> = row.get(5)?;
    let origin_position: Option<i64> = row.get(6)?;
    let recorded_at: i64 = row.get(7)?;

    let (origin_store, origin_position) = origin_store
        .zip(origin_position)
        .ok_or(BrowserEventStoreError::UnstampedEvent { position })?;
    let id = EventId::new(store_id(&origin_store)?, self::position(origin_position)?);
    let mut event = Event::new(event_type, data)?.with_tags(decode_tags(&tags)?);
    if let Some(metadata) = metadata {
        event = event.with_metadata(metadata);
    }
    Ok(SequencedEvent::new(
        position,
        id,
        RecordedAt::from_millis(recorded_at),
        event,
    ))
}

/// A stored position. SQLite's integers are signed and a position is not, and
/// is never zero.
///
/// # Errors
///
/// `stored` is zero or below.
pub(crate) fn position(stored: i64) -> Result<SequencePosition, BrowserEventStoreError> {
    to_position(stored).ok_or(BrowserEventStoreError::InvalidPosition(stored))
}

/// The same for either store, which name the failure each in its own error.
pub(crate) fn to_position(stored: i64) -> Option<SequencePosition> {
    u64::try_from(stored).ok().and_then(SequencePosition::new)
}

/// A position as SQLite holds one. A position past the end of its integers is
/// past every row too, so the largest integer means the same.
pub(crate) fn stored(position: SequencePosition) -> i64 {
    i64::try_from(position.get()).unwrap_or(i64::MAX)
}

/// A stored store identity.
///
/// # Errors
///
/// It is not sixteen bytes.
pub(crate) fn store_id(stored: &[u8]) -> Result<StoreId, BrowserEventStoreError> {
    let bytes: [u8; 16] = stored
        .try_into()
        .map_err(|_| BrowserEventStoreError::MalformedIdentity { len: stored.len() })?;
    Ok(StoreId::from_bytes(bytes))
}
