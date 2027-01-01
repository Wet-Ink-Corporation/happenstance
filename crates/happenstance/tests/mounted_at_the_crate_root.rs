//! The mount.
//!
//! A `testing` module that compiles but is never declared in `lib.rs` is not
//! delivered — it is reachable from this crate's own sources and from nowhere
//! else. Naming the three items through `happenstance::testing::…` is what makes
//! that a test failure rather than a discovery on docs.rs.

#![cfg(all(feature = "memory", feature = "json"))]

use happenstance::bytes::Bytes;
use happenstance::testing::{Decision, Given, assert_domain_event, given};
use happenstance::{Codec, CodecError, DecisionModel, DomainEvent, EventType, Tags};

/// Every item the design's `## Items` block lists, named through the crate root.
#[test]
fn testing_is_reachable_by_its_public_path() {
    // Named as values and as types, so neither a missing `pub` nor a missing
    // `pub mod` can pass. `Given` is `given`'s return type and the design's item
    // table omits it; it is named here because it cannot be private.
    let _: Given<Pinged> = given(Pinged {
        scope: Tags::empty(),
    });
    let _: fn(&[Ping]) = assert_domain_event::<Ping>;
    assert!(core::any::type_name::<Decision<Ping>>().contains("Decision"));
}

/// The smallest domain a boundary can be built from.
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Ping {
    Sent,
}

impl DomainEvent for Ping {
    const EVENT_TYPES: &'static [EventType] = &[EventType::from_static("PingSent")];

    fn event_type(&self) -> EventType {
        Self::EVENT_TYPES[0].clone()
    }

    fn tags(&self) -> Tags {
        Tags::empty()
    }

    fn encode<C: Codec>(&self, codec: &C) -> Result<Bytes, CodecError> {
        codec.encode(self)
    }

    fn decode<C: Codec>(codec: &C, _t: &EventType, data: &Bytes) -> Result<Self, CodecError> {
        codec.decode(data)
    }
}

#[derive(Debug, Clone)]
struct Pinged {
    scope: Tags,
}

impl DecisionModel for Pinged {
    type Event = Ping;

    fn scope(&self) -> &Tags {
        &self.scope
    }

    fn apply(&mut self, _event: Self::Event) {}
}
