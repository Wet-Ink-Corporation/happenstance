//! SY-35's log: events whose bytes no codec can read.

use alloc::format;
use alloc::vec;

use happenstance_core::{Event, EventId, EventType, RecordedAt, SequencePosition, StoreId, Tag};
use happenstance_sync::{EventGroup, PushBatch, ReplicatedEvent};

use crate::violation::Violation;

const SENSOR: StoreId = StoreId::from_bytes([0xB7; 16]);

const FRAME_CAPTURED: EventType = EventType::from_static("FrameCaptured");

/// Not UTF-8, and so not JSON, nor text of any kind: two bytes UTF-8 never
/// uses, a NUL, and a two-byte sequence its second byte does not continue.
const UNDECODABLE: &[u8] = b"\xFF\xFE\x00\xC3\x28";

/// Two events of one origin, a group each: one whose data no codec reads, and
/// one whose metadata none does. Apart, so the event a failure names says which
/// of the two the peer changed.
///
/// # Errors
///
/// A [`Violation`] of `clause` if one of the rule's own events is invalid.
pub(super) fn undecodable_log(clause: &'static str) -> Result<PushBatch, Violation> {
    let cases: [(&'static [u8], Option<&'static [u8]>); 2] =
        [(UNDECODABLE, None), (b"frame", Some(UNDECODABLE))];
    let mut groups = vec![];
    let mut position = SequencePosition::FIRST;
    for (data, metadata) in cases {
        let event = Event::new(FRAME_CAPTURED, data)
            .map_err(|error| {
                Violation::new(clause, format!("the rule's own event is invalid: {error}"))
            })?
            .with_tags([Tag::from_static("sensor:s1")].into_iter().collect());
        let event = match metadata {
            Some(bytes) => event.with_metadata(bytes),
            None => event,
        };
        groups.push(EventGroup::new(
            None,
            vec![ReplicatedEvent::new(
                EventId::new(SENSOR, position),
                RecordedAt::from_millis(1_800_000_000_000),
                event,
            )],
        ));
        position = position
            .next()
            .ok_or_else(|| Violation::new(clause, "the rule ran out of origin positions"))?;
    }
    Ok(PushBatch::new(groups))
}
