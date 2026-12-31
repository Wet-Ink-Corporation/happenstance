//! Which oversized local groups the far side already holds, because it sent
//! them.
//!
//! An edge pushes its whole log, what it pulled included: the far side skips
//! an event it holds, so an echo costs a few bytes and no bookkeeping. That
//! stops being true of a write group over the far side's declared limits. A
//! pull sends one anyway, alone (SY-41), but a push of it is refused by those
//! same limits, and a refusal of one group parks the edge. So an edge that
//! pulled an oversized group would park on handing it straight back (#565).
//!
//! The edge therefore remembers the events of each oversized group it pulled,
//! and passes over a local group made only of those. Everything else is still
//! pushed: this is an exception for the groups a push cannot carry, not a
//! second dedupe.

use alloc::collections::BTreeSet;

use happenstance_core::EventId;

use crate::identity::ReplicatedEvent;
use crate::peer::{EventGroup, PeerLimits};

/// The events of the oversized groups an edge pulled and has not yet passed
/// over on its push.
///
/// In memory only, and it need not be kept: an edge rebuilt without it learns
/// them again before it offers an oversized group. Without a resume token it
/// pulls the far log from the start anyway, and with one it goes back there.
///
/// Bounded by the oversized groups this edge itself pulled: one 24-byte
/// identity an event, dropped as the watermark moves past its group. An edge
/// restored at a watermark pulls again what lies below it, and keeps those
/// identities until it is dropped.
#[derive(Debug)]
pub(super) struct Echoes(BTreeSet<EventId>);

impl Echoes {
    pub(super) const fn new() -> Self {
        Self(BTreeSet::new())
    }

    /// Remembers each group of a pulled page that a push under `limits` could
    /// not hand back.
    pub(super) fn remember(&mut self, pulled: &[EventGroup], limits: &PeerLimits) {
        self.0.extend(
            pulled
                .iter()
                .filter(|group| oversized(&group.events, limits))
                .flat_map(|group| group.events.iter().map(|event| event.id)),
        );
    }

    /// Whether every event of `group` came from the far side in an oversized
    /// group. A group that gained a local compensation (SY-2) is not one: the
    /// far side has never seen the compensation.
    pub(super) fn hold(&self, group: &[ReplicatedEvent]) -> bool {
        !group.is_empty() && group.iter().all(|event| self.0.contains(&event.id))
    }

    /// Forgets `group`, which the watermark has moved past.
    pub(super) fn forget(&mut self, group: &[ReplicatedEvent]) {
        for event in group {
            self.0.remove(&event.id);
        }
    }
}

/// Whether a push holding only `group` would be over `limits`.
pub(super) fn oversized(group: &[ReplicatedEvent], limits: &PeerLimits) -> bool {
    let bytes: usize = group.iter().map(ReplicatedEvent::payload_len).sum();
    group.len() > limits.max_batch_events
        || bytes > limits.max_batch_bytes
        || group
            .iter()
            .any(|event| event.payload_len() > limits.max_event_bytes)
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::{Echoes, oversized};
    use crate::EventGroup;
    use crate::peer::limit_tests::{batch, tight};

    /// The groups of a one-group page whose events carry `lens` bytes.
    fn group(lens: &[usize]) -> EventGroup {
        EventGroup::new(None, batch(lens).events().cloned().collect())
    }

    /// `oversized` and the limits' own `admits` never disagree, so a group is
    /// remembered exactly when a push of it alone would be refused.
    #[test]
    fn a_group_is_oversized_exactly_when_the_limits_refuse_it_alone() {
        for lens in [
            &[4][..],
            &[5],
            &[0, 0, 0],
            &[0, 0, 0, 0],
            &[4, 4, 2],
            &[4, 4, 3],
        ] {
            let group = group(lens);
            let alone = crate::PushBatch::new(alloc::vec![group.clone()]);

            assert_eq!(
                oversized(&group.events, &tight()),
                !tight().admits(&alone),
                "{lens:?}"
            );
        }
    }

    #[test]
    fn a_group_within_the_limits_is_not_remembered() {
        let small = group(&[1]);
        let mut echoes = Echoes::new();

        echoes.remember(core::slice::from_ref(&small), &tight());

        assert!(!echoes.hold(&small.events));
    }

    /// A subset is still an echo: ingest skipped the rows the local store
    /// held. One event more is not, and that is what a compensation adds.
    #[test]
    fn a_subset_is_held_and_a_group_with_one_event_more_is_not() {
        let four = group(&[0, 0, 0, 0]);
        let five = group(&[0, 0, 0, 0, 0]);
        let mut echoes = Echoes::new();
        echoes.remember(core::slice::from_ref(&four), &tight());

        let subset: Vec<_> = four.events.iter().skip(1).cloned().collect();

        assert!(echoes.hold(&four.events));
        assert!(echoes.hold(&subset));
        assert!(!echoes.hold(&five.events));
        assert!(!echoes.hold(&[]));

        echoes.forget(&four.events);
        assert!(!echoes.hold(&four.events));
    }
}
