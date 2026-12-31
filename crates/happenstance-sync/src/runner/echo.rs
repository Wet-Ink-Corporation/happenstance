//! Which local groups the far side already holds, because it sent them.
//!
//! An edge pulls from the far side and pushes its own log, and the first ends
//! up in the second. Handing such an event back is harmless, because the far
//! side skips what it holds, and it is not free: with five devices on one hub,
//! four fifths of what they push is an echo, and a Durable Object writes and
//! deletes a row for each (#603). So the edge remembers what it pulled, and
//! passes over a local group made only of those events (SY-27, ADR-0130).
//!
//! The evidence is the far side's own answer on this edge, and never an event's
//! origin. A store can lack an event it minted, after a restore, and an origin
//! filter would withhold exactly that one.
//!
//! # Two kinds of memory
//!
//! A group within the far side's limits is remembered for economy only. Past
//! the cap the oldest are forgotten, and a forgotten one is pushed and skipped,
//! as every echo once was.
//!
//! A group **over** those limits has to be remembered. A pull sends one anyway,
//! alone (SY-41), but a push of it is refused, and a refusal of one group parks
//! the push (#565). So those are kept apart, and the cap does not reach them.

use alloc::collections::BTreeSet;
use core::mem;

use happenstance_core::EventId;

use crate::identity::ReplicatedEvent;
use crate::peer::{EventGroup, PeerLimits};

/// How many identities one generation of [`Echoes::recent`] holds. There are
/// two, so an edge keeps at least this many of the latest it pulled, and at
/// most twice as many: 16,384 identities, about 400 KB before what the sets
/// add.
///
/// Far more than one step pulls, because a step also passes over what it
/// pulled unless a backlog of local events lies in front.
const GENERATION: usize = 8_192;

/// The events an edge pulled and has not yet passed over on its push.
///
/// In memory only, and it need not be kept. An edge rebuilt without it pushes
/// a small echo, which is skipped. It learns an oversized one again before it
/// offers it: without a resume token it pulls the far log from the start
/// anyway, and with one it goes back there.
#[derive(Debug)]
pub(super) struct Echoes {
    /// Events of groups a push could carry, latest generation.
    recent: BTreeSet<EventId>,
    /// The generation before, dropped whole when `recent` fills. Two sets
    /// rather than one with an order beside it: forgetting the oldest then
    /// takes no second copy of every identity.
    older: BTreeSet<EventId>,
    /// Events of groups no push can carry.
    ///
    /// Bounded by the oversized groups this edge itself pulled, and dropped as
    /// the watermark moves past them. An edge restored at a watermark pulls
    /// again what lies below it, and keeps those until it is dropped.
    oversized: BTreeSet<EventId>,
}

impl Echoes {
    pub(super) const fn new() -> Self {
        Self {
            recent: BTreeSet::new(),
            older: BTreeSet::new(),
            oversized: BTreeSet::new(),
        }
    }

    /// Remembers what a pulled page held, once it has landed.
    ///
    /// Not an event in `diverged` (SY-42): the local store holds a different
    /// event under that identity, and the far side does not have it. It may have
    /// had it before, if it was restored since, so an identity remembered then
    /// is forgotten.
    pub(super) fn remember(
        &mut self,
        pulled: &[EventGroup],
        limits: &PeerLimits,
        diverged: &BTreeSet<EventId>,
    ) {
        self.forget(diverged.iter().copied());
        for group in pulled {
            let ids = group
                .events
                .iter()
                .map(|event| event.id)
                .filter(|id| !diverged.contains(id));
            if oversized(&group.events, limits) {
                self.oversized.extend(ids);
            } else {
                ids.for_each(|id| self.remember_small(id));
            }
        }
    }

    fn remember_small(&mut self, id: EventId) {
        if self.recent.len() >= GENERATION {
            self.older = mem::take(&mut self.recent);
        }
        self.recent.insert(id);
    }

    /// Whether the far side sent every event of `group` on this edge. A group
    /// that gained a local compensation (SY-2) is not one: the far side has
    /// never seen the compensation.
    pub(super) fn hold(&self, group: &[ReplicatedEvent]) -> bool {
        !group.is_empty()
            && group.iter().all(|event| {
                self.recent.contains(&event.id)
                    || self.older.contains(&event.id)
                    || self.oversized.contains(&event.id)
            })
    }

    /// Forgets `events`, which the watermark has moved past.
    pub(super) fn forget(&mut self, events: impl IntoIterator<Item = EventId>) {
        for id in events {
            self.recent.remove(&id);
            self.older.remove(&id);
            self.oversized.remove(&id);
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
    use alloc::collections::BTreeSet;
    use alloc::vec::Vec;

    use happenstance_core::EventId;

    use super::{Echoes, GENERATION, oversized};
    use crate::EventGroup;
    use crate::peer::PeerLimits;
    use crate::peer::limit_tests::{batch, tight};

    /// The groups of a one-group page whose events carry `lens` bytes.
    fn group(lens: &[usize]) -> EventGroup {
        EventGroup::new(None, batch(lens).events().cloned().collect())
    }

    fn remember(echoes: &mut Echoes, group: &EventGroup, limits: &PeerLimits) {
        echoes.remember(core::slice::from_ref(group), limits, &BTreeSet::new());
    }

    fn ids(group: &EventGroup) -> Vec<EventId> {
        group.events.iter().map(|event| event.id).collect()
    }

    /// `oversized` and the limits' own `admits` never disagree, so a group is
    /// kept past the cap exactly when a push of it alone would be refused.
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

    /// A subset is still an echo: ingest skipped the rows the local store
    /// held. One event more is not, and that is what a compensation adds.
    /// Three events are within `tight`'s limits and four are over them.
    #[test]
    fn a_subset_is_held_and_a_group_with_one_event_more_is_not() {
        for count in [3, 4] {
            let pulled = group(&alloc::vec![0; count]);
            let longer = group(&alloc::vec![0; count + 1]);
            let mut echoes = Echoes::new();
            remember(&mut echoes, &pulled, &tight());

            let subset: Vec<_> = pulled.events.iter().skip(1).cloned().collect();

            assert!(echoes.hold(&pulled.events), "{count}");
            assert!(echoes.hold(&subset), "{count}");
            assert!(!echoes.hold(&longer.events), "{count}");
            assert!(!echoes.hold(&[]), "{count}");

            echoes.forget(ids(&pulled));
            assert!(!echoes.hold(&pulled.events), "{count}");
        }
    }

    /// Also when it was pulled before it diverged: the far side was restored in
    /// between, and gave the identity to another event.
    #[test]
    fn a_diverged_identity_is_not_remembered() {
        let pulled = group(&[0, 0]);
        let (first, second) = pulled.events.split_at(1);
        let clash = first.iter().map(|event| event.id).collect();

        for pulled_before in [false, true] {
            let mut echoes = Echoes::new();
            if pulled_before {
                remember(&mut echoes, &pulled, &tight());
            }

            echoes.remember(core::slice::from_ref(&pulled), &tight(), &clash);

            assert!(!echoes.hold(first), "pulled before: {pulled_before}");
            assert!(echoes.hold(second), "pulled before: {pulled_before}");
        }
    }

    /// The cap drops the oldest small groups and never an oversized one.
    /// Rejects a memory that stops learning once it is full: an edge restored
    /// over a long log would fill it with what lies below its watermark, and
    /// recognise nothing after.
    #[test]
    fn past_the_cap_the_latest_are_kept_and_the_oversized_never_dropped() {
        let every = group(&alloc::vec![0; 2 * GENERATION + 5]);
        let (over, small) = every.events.split_at(4);
        let mut echoes = Echoes::new();

        remember(&mut echoes, &EventGroup::new(None, over.to_vec()), &tight());
        for event in small {
            let one = EventGroup::new(None, alloc::vec![event.clone()]);
            remember(&mut echoes, &one, &tight());
        }

        assert!(echoes.hold(over), "an oversized group was dropped");
        assert!(echoes.hold(&small[small.len() - GENERATION..]));
        assert!(!echoes.hold(&small[..1]), "the oldest is still held");
        assert!(echoes.recent.len() + echoes.older.len() <= 2 * GENERATION);
    }
}
