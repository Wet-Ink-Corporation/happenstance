//! What a push would hold once decoded, counted without holding it (#707).
//!
//! A cap on a request's bytes does not bound its memory. A tag of one byte is
//! two bytes on the wire and about 32 decoded, and a guard that matches every
//! event is two and about 55, so 5 MB of either can take more than half the
//! 128 MB a Durable Object has. [`PushSize`] reads the same bytes as
//! [`PushBatch`](crate::PushBatch) and keeps two numbers, so a server can
//! refuse a push before it pays for it.
//!
//! # Why mirrors and not a limit inside the decoder
//!
//! Serde hands a `Deserialize` no context, so a budget spent while the real
//! types decode would need a wrapper around every method of `Deserializer`, or
//! a thread-local. Reading twice is less code, costs no memory, and keeps the
//! message types ignorant of limits. What it costs is that the mirrors below
//! have to agree with the types they stand for, field for field and in order,
//! since postcard writes no names. Nothing in the type system holds that; the
//! tests here do, by measuring what the real encoder wrote.

use core::fmt;
use core::marker::PhantomData;

use happenstance_core::{EventId, RecordedAt, SequencePosition};
use serde::de::{self, Deserialize, Deserializer, SeqAccess, Visitor};

/// How much a [`PushBatch`](crate::PushBatch) holds.
///
/// Not a constant-time estimate of bytes, which would differ by target: the
/// decoder allocates per element of a sequence, so elements are what is counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PushSize {
    /// The events, over every group.
    pub(crate) events: usize,
    /// The elements of every sequence: groups, events, tags, guards, query
    /// items and event types.
    pub(crate) parts: usize,
}

impl PushSize {
    /// Both counts together. Saturating, though neither can pass the length of
    /// the buffer it was read from.
    const fn plus(self, other: Self) -> Self {
        Self {
            events: self.events.saturating_add(other.events),
            parts: self.parts.saturating_add(other.parts),
        }
    }
}

impl<'de> Deserialize<'de> for PushSize {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        PushBatchShape::deserialize(deserializer).map(|batch| batch.groups.0)
    }
}

/// A mirror that knows what the value it read would hold.
trait Measured {
    fn size(&self) -> PushSize;
}

/// A sequence of `T`, read for its size and dropped an element at a time.
struct Each<T>(PushSize, PhantomData<T>);

impl<'de, T: Deserialize<'de> + Measured> Deserialize<'de> for Each<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Elements<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de> + Measured> Visitor<'de> for Elements<T> {
            type Value = PushSize;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a sequence")
            }

            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut sequence: A,
            ) -> Result<Self::Value, A::Error> {
                let mut size = PushSize::default();
                while let Some(element) = sequence.next_element::<T>()? {
                    size = size.plus(element.size()).plus(PushSize {
                        events: 0,
                        parts: 1,
                    });
                }
                Ok(size)
            }
        }

        deserializer
            .deserialize_seq(Elements::<T>(PhantomData))
            .map(|size| Self(size, PhantomData))
    }
}

/// A string or a byte string, passed over. Its bytes are bounded by the
/// request's, so it holds nothing worth counting.
struct Skipped;

struct SkippedVisitor;

impl Visitor<'_> for SkippedVisitor {
    type Value = Skipped;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a string or a byte string")
    }

    fn visit_str<E: de::Error>(self, _text: &str) -> Result<Skipped, E> {
        Ok(Skipped)
    }

    fn visit_bytes<E: de::Error>(self, _bytes: &[u8]) -> Result<Skipped, E> {
        Ok(Skipped)
    }
}

/// An event type or a tag.
struct Text;

impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_str(SkippedVisitor)
            .map(|Skipped| Self)
    }
}

impl Measured for Text {
    fn size(&self) -> PushSize {
        PushSize::default()
    }
}

/// A payload or metadata.
struct Blob;

impl<'de> Deserialize<'de> for Blob {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer
            .deserialize_bytes(SkippedVisitor)
            .map(|Skipped| Self)
    }
}

/// [`PushBatch`](crate::PushBatch).
#[derive(serde::Deserialize)]
struct PushBatchShape {
    groups: Each<GroupShape>,
}

/// [`EventGroup`](crate::EventGroup).
#[derive(serde::Deserialize)]
struct GroupShape {
    guard: Option<ConditionShape>,
    events: Each<EventShape>,
}

impl Measured for GroupShape {
    fn size(&self) -> PushSize {
        let events = self.events.0;
        self.guard
            .as_ref()
            .map_or(events, |guard| events.plus(guard.guards.0))
    }
}

/// [`AppendCondition`](happenstance_core::AppendCondition).
#[derive(serde::Deserialize)]
struct ConditionShape {
    guards: Each<GuardShape>,
}

/// [`Guard`](happenstance_core::Guard).
#[derive(serde::Deserialize)]
struct GuardShape {
    query: QueryShape,
    #[serde(rename = "after")]
    _after: Option<SequencePosition>,
}

impl Measured for GuardShape {
    fn size(&self) -> PushSize {
        match &self.query {
            QueryShape::All => PushSize::default(),
            QueryShape::Items(items) => items.0,
        }
    }
}

/// [`Query`](happenstance_core::Query).
#[derive(serde::Deserialize)]
enum QueryShape {
    All,
    Items(Each<ItemShape>),
}

/// [`QueryItem`](happenstance_core::QueryItem).
#[derive(serde::Deserialize)]
struct ItemShape {
    types: Each<Text>,
    tags: Each<Text>,
}

impl Measured for ItemShape {
    fn size(&self) -> PushSize {
        self.types.0.plus(self.tags.0)
    }
}

/// [`ReplicatedEvent`](crate::ReplicatedEvent).
#[derive(serde::Deserialize)]
struct EventShape {
    #[serde(rename = "id")]
    _id: EventId,
    #[serde(rename = "recorded_at")]
    _recorded_at: RecordedAt,
    event: PayloadShape,
}

impl Measured for EventShape {
    fn size(&self) -> PushSize {
        self.event.tags.0.plus(PushSize {
            events: 1,
            parts: 0,
        })
    }
}

/// [`Event`](happenstance_core::Event).
#[derive(serde::Deserialize)]
struct PayloadShape {
    #[serde(rename = "event_type")]
    _event_type: Text,
    #[serde(rename = "data")]
    _data: Blob,
    tags: Each<Text>,
    #[serde(rename = "metadata")]
    _metadata: Option<Blob>,
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use alloc::vec::Vec;

    use happenstance_core::{
        AppendCondition, Event, EventId, EventType, Query, QueryItem, RecordedAt, SequencePosition,
        StoreId, Tag, Tags,
    };

    use super::PushSize;
    use crate::wire::{CodecError, Route, decode, encode};
    use crate::{EventGroup, PushBatch, ReplicatedEvent};

    fn tags(values: &[&str]) -> Tags {
        values
            .iter()
            .map(|value| Tag::new(*value).expect("a short tag is valid"))
            .collect()
    }

    fn event(position: u64, event: Event) -> ReplicatedEvent {
        ReplicatedEvent::new(
            EventId::new(
                StoreId::from_bytes([0xA7; 16]),
                SequencePosition::new(position).expect("not zero"),
            ),
            RecordedAt::from_millis(-1_800_000_000_000),
            event,
        )
    }

    fn measure(batch: &PushBatch) -> Result<PushSize, CodecError> {
        let bytes = encode(Route::Push, batch).expect("a batch encodes");
        decode::<PushSize>(Route::Push, &bytes)
    }

    /// Every field of every mirrored type, filled. A field the mirrors miss,
    /// add or reorder leaves bytes over or misreads what follows, so the
    /// measure errs or the counts are wrong.
    #[test]
    fn a_batch_using_every_field_is_measured_to_its_last_byte() {
        let item = QueryItem::new(
            ["Opened", "Closed"].map(|name| EventType::new(name).expect("a short type")),
            tags(&["door:1", "door:2", "door:3"]),
        )
        .expect("the item matches on something");
        let guard =
            AppendCondition::new(Query::from_items([item.clone(), item]).expect("two items"))
                .after_every_guard(SequencePosition::new(300).expect("not zero"));
        let full = Event::new("Opened", vec![0xFF; 300])
            .expect("a short type is valid")
            .with_tags(tags(&["door:1", "door:2"]))
            .with_metadata(vec![0x00, 0xFE]);
        let bare = Event::new("Closed", Vec::new()).expect("a short type is valid");
        let batch = PushBatch::new(vec![
            EventGroup::new(
                Some(guard),
                vec![event(200, full), event(201, bare.clone())],
            ),
            EventGroup::new(
                Some(AppendCondition::new(Query::All)),
                vec![event(202, bare)],
            ),
        ]);

        // Two groups and three events; two tags on an event; two guards, and
        // in the first two items of two types and three tags each.
        assert_eq!(
            measure(&batch),
            Ok(PushSize {
                events: 3,
                parts: 2 + 3 + 2 + 2 + 2 * (1 + 2 + 3),
            })
        );
    }

    #[test]
    fn an_empty_batch_holds_nothing() {
        assert_eq!(
            measure(&PushBatch::new(Vec::new())),
            Ok(PushSize::default())
        );
    }

    #[test]
    fn a_cut_batch_is_malformed_as_it_is_for_the_decoder() {
        let bare = Event::new("Closed", Vec::new()).expect("a short type is valid");
        let batch = PushBatch::new(vec![EventGroup::new(None, vec![event(1, bare)])]);
        let bytes = encode(Route::Push, &batch).expect("a batch encodes");
        let cut = bytes.split_last().expect("not empty").1;

        assert!(matches!(
            decode::<PushSize>(Route::Push, cut),
            Err(CodecError::Malformed { .. })
        ));
    }
}
