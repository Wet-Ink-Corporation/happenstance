//! The event a projection's `apply` is handed, and its identity.
//!
//! Its own module rather than a section of `runner.rs`, which is already the
//! longest file in the crate, and a top-level one rather than
//! `runner/delivered.rs`, because `tests/doc_budget.rs` reads `src/*.rs` and
//! nothing below it: a nested file would escape the density budget unseen.

use happenstance_core::EventId;
use happenstance_core::bytes::Bytes;

/// One decoded event handed to `Projection::apply`, and its identity.
///
/// It is the argument of [`Projection::apply`](crate::Projection::apply), and
/// of [`DecisionModel::apply_delivered`][dm].
/// [`into_event`](Self::into_event) gives back the application's own enum to
/// match on, and [`event`](Self::event) borrows it.
///
/// [`id`](Self::id) is the event's identity: the store that **originated** it
/// and the position it was given there. Both are the same on every replica
/// that holds the event, so a read model keyed on them agrees across replicas.
///
/// # There is no arrival position, on purpose
///
/// Nothing here yields the position the event was read at, the local
/// [`SequencedEvent::position`](happenstance_core::SequencedEvent::position).
/// Two replicas that ingested the same events in different orders assign them
/// different local positions, so a read model that folded one in would differ
/// between replicas that hold the same log (SY-21). `id().position()` is the
/// **origin's** position, which every replica shares, and it is allowed.
///
/// The first fence compiles, and is the control: it is what goes red if this
/// type or its accessors are renamed.
///
/// ```
/// use happenstance::{Delivered, EventId};
/// fn inspect(delivered: &Delivered<u8>) -> (EventId, u8) {
///     (delivered.id(), *delivered.event())
/// }
/// # let _ = inspect;
/// ```
///
/// The second asks for the arrival position, and does not compile, because
/// there is no such method. Rustdoc 1.97.1 does not check the error code on a
/// `compile_fail` fence (RS-62-1), so the `E0599` below is a statement of
/// intent and the control above is what keeps this fence honest.
///
/// ```compile_fail,E0599
/// use happenstance::Delivered;
/// fn leak(delivered: &Delivered<u8>) {
///     let _ = delivered.position();
/// }
/// # let _ = leak;
/// ```
///
/// `#[non_exhaustive]` although every field is private already: it costs
/// nothing, and it says on the page that a later fact may join these.
///
/// [dm]: crate::DecisionModel::apply_delivered
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Delivered<E> {
    id: EventId,
    event: E,
    metadata: Option<Bytes>,
}

impl<E> Delivered<E> {
    /// Pairs a decoded event with the identity it was read under.
    ///
    /// It is public so that an application can unit-test its own `apply`
    /// without a store or a runner. It takes an [`EventId`], so a local
    /// position has nowhere to go. A later fact, such as when the event was
    /// recorded, arrives the way [`with_metadata`](Self::with_metadata) did,
    /// and this keeps its two arguments.
    ///
    /// Not `const`, deliberately: constness is a promise a later field might
    /// not be able to keep, and nothing needs a `Delivered` at compile time.
    #[must_use]
    pub fn new(id: EventId, event: E) -> Self {
        Self {
            id,
            event,
            metadata: None,
        }
    }

    /// The same event, carrying `metadata` as the application's own.
    ///
    /// Empty metadata is none, as it is on an event read from a store: once
    /// stored, the two are the same bytes.
    #[must_use]
    pub fn with_metadata(mut self, metadata: impl Into<Bytes>) -> Self {
        self.metadata = Some(metadata.into()).filter(|own| !own.is_empty());
        self
    }

    /// The application's own metadata: who acted, what caused it.
    ///
    /// The bytes a command was given through
    /// [`commit_with_metadata`](crate::commit_with_metadata), with the codec
    /// tag this crate writes before them taken off. An event written without
    /// this crate has no tag, and hands back everything it was stored with.
    ///
    /// `None` when there is none, which is every event `commit` writes. An
    /// empty value reads back as `None` too.
    ///
    /// The bytes are as opaque here as they were on the way in. Decode them
    /// with whatever wrote them, and keep reading the shapes you wrote before.
    #[must_use]
    pub const fn metadata(&self) -> Option<&Bytes> {
        self.metadata.as_ref()
    }

    /// The event's identity: its origin store and its position there.
    ///
    /// By value, because an [`EventId`] is `Copy`.
    #[must_use]
    pub const fn id(&self) -> EventId {
        self.id
    }

    /// The decoded event, borrowed.
    #[must_use]
    pub const fn event(&self) -> &E {
        &self.event
    }

    /// The decoded event, by value: the application's own enum to match on.
    #[must_use]
    pub fn into_event(self) -> E {
        self.event
    }
}

#[cfg(test)]
mod tests {
    use happenstance_core::{EventId, SequencePosition, StoreId};

    use super::Delivered;

    #[test]
    fn delivered_carries_its_identity_and_its_event() {
        let position = SequencePosition::new(30).expect("thirty is not zero");
        let id = EventId::new(StoreId::from_bytes([7; 16]), position);

        let delivered = Delivered::new(id, 7u8);

        assert_eq!(delivered.id(), id);
        assert_eq!(*delivered.event(), 7);
        assert_eq!(delivered.into_event(), 7);
    }
}
