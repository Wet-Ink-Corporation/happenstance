//! One write group as a record: the variable-width part of a backup file.
//!
//! Written out field by field against the layout in [`backup`](crate::backup),
//! which is permanent. Do not replace it with a derive: the file would then
//! change whenever a Rust type did.

use alloc::string::String;
use alloc::vec::Vec;

use happenstance_core::bytes::Bytes;
use happenstance_core::{
    AppendCondition, Event, EventId, EventType, Query, QueryItem, RecordedAt, SequencePosition,
    StoreId, Tag, Tags,
};

use super::error::FileError;
use super::format::{malformed, position_or_zero};
use crate::identity::ReplicatedEvent;
use crate::write_group::WriteGroup;

/// The most bytes a varint of 64 bits takes.
const MAX_VARINT_LEN: usize = 10;

/// Appends `group`'s record, its length first, to `out`. `origin` is the store
/// the file is exported from.
pub(super) fn encode(group: &WriteGroup, origin: StoreId, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    put_varint(&mut body, group.first().get());
    put_guard(&mut body, group.guard());
    put_len(&mut body, group.events().len());
    for event in group.events() {
        put_event(&mut body, event, origin);
    }
    put_blob(out, &body);
}

/// The group in `body`, a record without its length.
pub(super) fn decode(body: &[u8], origin: StoreId) -> Result<WriteGroup, FileError> {
    let mut body = Body(body);
    let first = body.position()?;
    let guard = body.guard()?;
    let more = body
        .len()?
        .checked_sub(1)
        .ok_or(malformed("a group holds no event"))?;
    let mut group = WriteGroup::new(first, guard, body.event(origin)?);
    for _ in 0..more {
        group.push(body.event(origin)?);
    }
    if body.0.is_empty() {
        Ok(group)
    } else {
        Err(malformed("a record is longer than its group"))
    }
}

/// A record's length at the front of `bytes`, and how many bytes it took to say.
/// `None` when `bytes` stops before the varint does.
pub(super) fn leading_len(bytes: &[u8]) -> Result<Option<(u64, usize)>, FileError> {
    let mut value = 0_u64;
    for (index, (&byte, shift)) in bytes
        .iter()
        .zip((0_u32..).step_by(7))
        .take(MAX_VARINT_LEN)
        .enumerate()
    {
        let bits = u64::from(byte & 0x7f);
        // Shifting out and back finds bits that a `u64` has no room for.
        let placed = bits << shift;
        if placed >> shift != bits {
            return Err(malformed("a number is over 64 bits"));
        }
        value |= placed;
        if byte & 0x80 == 0 {
            if byte == 0 && index > 0 {
                return Err(malformed("a number is not in its shortest form"));
            }
            return Ok(Some((value, index.saturating_add(1))));
        }
    }
    if bytes.len() >= MAX_VARINT_LEN {
        Err(malformed("a number is over 64 bits"))
    } else {
        Ok(None)
    }
}

fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value > 0x7f {
        let [low, ..] = value.to_le_bytes();
        out.push(low | 0x80);
        value >>= 7;
    }
    let [low, ..] = value.to_le_bytes();
    out.push(low);
}

fn put_len(out: &mut Vec<u8>, len: usize) {
    // Total: no target has a `usize` wider than 64 bits.
    put_varint(out, u64::try_from(len).unwrap_or(u64::MAX));
}

fn put_blob(out: &mut Vec<u8>, bytes: &[u8]) {
    put_len(out, bytes.len());
    out.extend_from_slice(bytes);
}

fn put_tags(out: &mut Vec<u8>, tags: &Tags) {
    put_len(out, tags.len());
    for tag in tags {
        put_blob(out, tag.as_str().as_bytes());
    }
}

fn put_guard(out: &mut Vec<u8>, guard: Option<&AppendCondition>) {
    let clauses = guard.map(AppendCondition::guards).unwrap_or_default();
    put_len(out, clauses.len());
    for clause in clauses {
        put_varint(out, position_or_zero(clause.after));
        // `None` is the query that matches everything, and a query of items is
        // never empty, so a count of 0 is free to mean the first.
        let items = clause.query.items().unwrap_or_default();
        put_len(out, items.len());
        for item in items {
            put_len(out, item.types().len());
            for event_type in item.types() {
                put_blob(out, event_type.as_str().as_bytes());
            }
            put_tags(out, item.tags());
        }
    }
}

fn put_event(out: &mut Vec<u8>, event: &ReplicatedEvent, origin: StoreId) {
    if event.id.store() == origin {
        out.push(0);
    } else {
        out.push(1);
        out.extend(event.id.store().to_bytes());
    }
    put_varint(out, event.id.position().get());
    out.extend(event.recorded_at.as_millis().to_le_bytes());
    put_blob(out, event.event.event_type().as_str().as_bytes());
    put_tags(out, event.event.tags());
    match event.event.metadata() {
        None => out.push(0),
        Some(metadata) => {
            out.push(1);
            put_blob(out, metadata);
        }
    }
    put_blob(out, event.event.data());
}

/// What is left of a record.
struct Body<'a>(&'a [u8]);

impl<'a> Body<'a> {
    fn fixed<const N: usize>(&mut self) -> Result<[u8; N], FileError> {
        let (field, rest) = self.0.split_first_chunk::<N>().ok_or(SHORT)?;
        self.0 = rest;
        Ok(*field)
    }

    fn varint(&mut self) -> Result<u64, FileError> {
        let (value, taken) = leading_len(self.0)?.ok_or(SHORT)?;
        self.0 = self.0.get(taken..).ok_or(SHORT)?;
        Ok(value)
    }

    fn len(&mut self) -> Result<usize, FileError> {
        usize::try_from(self.varint()?).map_err(|_| malformed("a length is over this target's"))
    }

    fn position(&mut self) -> Result<SequencePosition, FileError> {
        SequencePosition::new(self.varint()?).ok_or(malformed("a position is 0"))
    }

    fn blob(&mut self) -> Result<&'a [u8], FileError> {
        let len = self.len()?;
        let (blob, rest) = self.0.split_at_checked(len).ok_or(SHORT)?;
        self.0 = rest;
        Ok(blob)
    }

    fn text(&mut self) -> Result<String, FileError> {
        core::str::from_utf8(self.blob()?)
            .map(String::from)
            .map_err(|_| malformed("a text is not UTF-8"))
    }

    fn event_type(&mut self) -> Result<EventType, FileError> {
        EventType::new(self.text()?).map_err(|_| malformed("an event type is invalid"))
    }

    // The counts below are read and never allocated for: each item takes at
    // least a byte, so a count over what is left fails at the record's end.

    fn tags(&mut self) -> Result<Tags, FileError> {
        let count = self.len()?;
        let tags: Vec<Tag> = (0..count)
            .map(|_| Tag::new(self.text()?).map_err(|_| malformed("a tag is invalid")))
            .collect::<Result<_, _>>()?;
        // `Tags` would sort them and drop a repeat without a word.
        if !tags.is_sorted_by(|a, b| a < b) {
            return Err(malformed("tags are repeated or out of order"));
        }
        Ok(tags.into_iter().collect())
    }

    fn query(&mut self) -> Result<Query, FileError> {
        let count = self.len()?;
        if count == 0 {
            return Ok(Query::all());
        }
        let items: Vec<QueryItem> = (0..count)
            .map(|_| self.query_item())
            .collect::<Result<_, _>>()?;
        Query::from_items(items).map_err(|_| malformed("a query is invalid"))
    }

    fn query_item(&mut self) -> Result<QueryItem, FileError> {
        let count = self.len()?;
        let types: Vec<EventType> = (0..count)
            .map(|_| self.event_type())
            .collect::<Result<_, _>>()?;
        if !types.is_sorted_by(|a, b| a < b) {
            return Err(malformed("event types are repeated or out of order"));
        }
        QueryItem::new(types, self.tags()?).map_err(|_| malformed("a query item is invalid"))
    }

    fn guard(&mut self) -> Result<Option<AppendCondition>, FileError> {
        let count = self.len()?;
        let mut guard: Option<AppendCondition> = None;
        for _ in 0..count {
            let after = SequencePosition::new(self.varint()?);
            let query = self.query()?;
            guard = Some(match guard {
                None => AppendCondition::new(query).after_every_guard_opt(after),
                Some(guard) => guard.and_guard(query, after),
            });
        }
        Ok(guard)
    }

    fn event(&mut self, origin: StoreId) -> Result<ReplicatedEvent, FileError> {
        let (store, spelled) = match self.fixed()? {
            [0] => (origin, false),
            [1] => (StoreId::from_bytes(self.fixed()?), true),
            _ => return Err(malformed("an event has an unknown kind of origin")),
        };
        if spelled && store == origin {
            return Err(malformed("an event spells out the exporting store"));
        }
        let id = EventId::new(store, self.position()?);
        let recorded_at = RecordedAt::from_millis(i64::from_le_bytes(self.fixed()?));
        let event_type = self.event_type()?;
        let tags = self.tags()?;
        let metadata = match self.fixed()? {
            [0] => None,
            [1] => Some(self.blob()?),
            _ => return Err(malformed("an event has an unknown kind of metadata")),
        };
        let event = Event::new(event_type, Bytes::copy_from_slice(self.blob()?))
            .map_err(|_| malformed("an event type is invalid"))?
            .with_tags(tags);
        let event = match metadata {
            None => event,
            Some(metadata) => event.with_metadata(Bytes::copy_from_slice(metadata)),
        };
        Ok(ReplicatedEvent::new(id, recorded_at, event))
    }
}

/// A record that stops before its group does.
const SHORT: FileError = malformed("a record is shorter than its group");

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use happenstance_core::StoreId;

    use super::{decode, leading_len, malformed, put_blob, put_len, put_varint};

    const ORIGIN: StoreId = StoreId::from_bytes([1; 16]);

    /// A record of one event, from the parts the layout holds to one spelling.
    fn record(types: &[&str], origin: &[u8], tags: &[&str]) -> Vec<u8> {
        let mut body = Vec::new();
        let put_texts = |body: &mut Vec<u8>, texts: &[&str]| {
            put_len(body, texts.len());
            for text in texts {
                put_blob(body, text.as_bytes());
            }
        };
        put_varint(&mut body, 1);
        // A guard of one clause, with no boundary and one item.
        body.extend([1, 0, 1]);
        put_texts(&mut body, types);
        put_texts(&mut body, &["k:v"]);
        put_len(&mut body, 1);
        body.extend(origin);
        put_varint(&mut body, 1);
        body.extend(0_i64.to_le_bytes());
        put_blob(&mut body, b"Opened");
        put_texts(&mut body, tags);
        // No metadata, and no data.
        body.extend([0, 0]);
        body
    }

    #[test]
    fn a_record_has_one_spelling() {
        let other = [&[1][..], &[9; 16]].concat();
        let own = [&[1][..], &[1; 16]].concat();
        let types = "event types are repeated or out of order";
        let tags = "tags are repeated or out of order";
        assert!(
            decode(&record(&["A", "B"], &other, &["a:1", "b:2"]), ORIGIN).is_ok(),
            "the control"
        );
        for (record, what) in [
            (record(&["B", "A"], &[0], &[]), types),
            (record(&["A", "A"], &[0], &[]), types),
            (record(&["A"], &[0], &["b:2", "a:1"]), tags),
            (record(&["A"], &[0], &["a:1", "a:1"]), tags),
            (
                record(&["A"], &own, &[]),
                "an event spells out the exporting store",
            ),
        ] {
            assert_eq!(decode(&record, ORIGIN), Err(malformed(what)));
        }
    }

    #[test]
    fn a_number_round_trips_at_every_width() {
        for value in [0, 1, 127, 128, 16_383, 16_384, u64::MAX - 1, u64::MAX] {
            let mut bytes = Vec::new();
            put_varint(&mut bytes, value);
            assert_eq!(leading_len(&bytes), Ok(Some((value, bytes.len()))));
            for cut in 0..bytes.len() {
                let front = bytes.get(..cut).expect("a cut inside the number");
                assert_eq!(leading_len(front), Ok(None), "{value} cut at {cut}");
            }
        }
    }

    #[test]
    fn a_number_that_is_too_wide_or_padded_is_refused() {
        // One more bit than a `u64` holds, then no end at all, then a padded 1.
        let wide = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02];
        let too_wide = Err(malformed("a number is over 64 bits"));
        assert_eq!(leading_len(&wide), too_wide);
        assert_eq!(leading_len(&[0xff; 12]), too_wide);
        assert_eq!(
            leading_len(&[0x81, 0x00]),
            Err(malformed("a number is not in its shortest form"))
        );
    }
}
