//! The seal behind [`Boundary`](crate::Boundary).
//!
//! `Sealed` is `pub` inside a private module, which is the only spelling that
//! is both nameable as a supertrait of a public trait and unnameable outside
//! this crate. `pub(crate)` would make `Boundary` "more private than" its own
//! bound; a public marker trait would be no seal at all.

use happenstance_core::{InvalidQuery, Query, SequencedEvent};

use crate::DecisionModel;
use crate::boundary::{AtLeastOneType, derive_query};
use crate::codec::{Codec, CodecError};
use crate::domain::DomainEvent;

/// Implemented for every decision model, and for tuples of them.
///
/// Nothing else can implement it, because nothing else can name it.
///
/// It also carries the command loop's way of folding a read: derive once what
/// each member nominates, then ask that for every event. It sits here rather
/// than on `Boundary` so that `Boundary`'s public shape does not grow by it.
#[allow(
    unreachable_pub,
    reason = "pub in a private module is the sealed-supertrait spelling"
)]
pub trait Sealed {
    /// What this boundary nominates: one [`Query`] per model, in member order.
    ///
    /// `Send + Sync` because the loop holds one across the read's awaits.
    /// Without it here, every function that spawns the loop over a generic
    /// `B: Boundary` would stop compiling until its author bounded a type this
    /// crate does not document.
    #[doc(hidden)]
    type Nomination: Send + Sync;

    /// Derives what this boundary nominates, as it stands now.
    ///
    /// For one read, and never kept past it: the value answers for the model
    /// it was derived from, so the loop derives it beside the query it is about
    /// to read with, and again on every attempt.
    ///
    /// # Errors
    ///
    /// As [`Boundary::query`](crate::Boundary::query).
    #[doc(hidden)]
    fn nominate(&self, _: Internal) -> Result<Self::Nomination, InvalidQuery>;

    /// Decodes `event` and folds it into each member that nominated it.
    ///
    /// # Errors
    ///
    /// As [`Boundary::absorb`](crate::Boundary::absorb).
    #[doc(hidden)]
    fn absorb_nominated<C: Codec>(
        &mut self,
        _: Internal,
        nomination: &Self::Nomination,
        event: &SequencedEvent,
        codec: &C,
    ) -> Result<(), CodecError>;
}

/// Proof that a call came from inside this crate.
///
/// A supertrait's methods are callable through a bound, so `B: Boundary` alone
/// would put [`Sealed`]'s in reach of a downstream generic function. They take
/// one of these, and nothing outside the crate can name it.
#[derive(Debug, Clone, Copy)]
pub struct Internal;

impl<M: DecisionModel> Sealed for M {
    type Nomination = Query;

    fn nominate(&self, _: Internal) -> Result<Query, InvalidQuery> {
        // Reading the `const` is what evaluates it, here, once per model.
        let () = AtLeastOneType::<M::Event>::CHECKED;
        derive_query(M::Event::EVENT_TYPES, self.scope())
    }

    fn absorb_nominated<C: Codec>(
        &mut self,
        _: Internal,
        nomination: &Query,
        event: &SequencedEvent,
        codec: &C,
    ) -> Result<(), CodecError> {
        // The nomination check *is* the derived query, asked. A second
        // predicate spelled from the same two inputs would be the second place
        // the event set is named, which is the defect `Boundary` removes; and
        // `Query::matches` is the contract's only filter vocabulary — there is
        // no other one to reach for.
        if !nomination.matches(event.event.event_type(), event.event.tags()) {
            return Ok(());
        }

        // Through the tag, not straight to the codec in hand: an event written
        // under another encoding decodes under the one its own tag names, so a
        // store that holds two generations folds into one model without the
        // caller branching on encoding anywhere.
        let delivered = crate::codec::decode_event::<M::Event, C>(codec, event)?;
        self.apply_delivered(delivered);
        Ok(())
    }
}
