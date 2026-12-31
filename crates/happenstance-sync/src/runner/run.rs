//! The local write groups one step offers, and what it read past them.

use alloc::vec::Vec;
use core::num::NonZeroUsize;

use happenstance_core::{EventId, SequencePosition};

use super::Pending;
use super::echo::Echoes;
use crate::peer::{EventGroup, PeerLimits, PullBatchLimit, Waiting};
use crate::write_group::{GroupPage, WriteGroup};

/// A page of the local log. The edge takes the groups the far side sent off its
/// head before it is gathered into a [`Run`].
pub(super) struct Page {
    pub(super) groups: Vec<WriteGroup>,
    /// Whether anything may lie past the page: the store said so, or the page
    /// filled the read.
    pub(super) bounded: bool,
}

impl Page {
    pub(super) fn new(page: GroupPage, read_limit: NonZeroUsize) -> Self {
        let read: usize = page.groups.iter().map(|group| group.events().len()).sum();
        Self {
            // The store's `Waiting::Nothing` is believed only when the page did
            // not fill the read: a page cut by its own budget is reported as a
            // lower bound, as the per-event read before it was, so a reader
            // never takes a bound for an exact figure.
            bounded: page.waiting != Waiting::Nothing || read >= read_limit.get(),
            groups: page.groups,
        }
    }
}

/// The groups a push carries, in local order, and the count of those it left.
pub(super) struct Run {
    /// One wire group per local write group, each whole (I-7).
    pub(super) groups: Vec<EventGroup>,
    /// How many events `groups` carries.
    pub(super) events: usize,
    /// How many events the page held past `groups`.
    pub(super) left: usize,
    /// The [`first`](crate::WriteGroup::first) position of the last group in
    /// `groups`, or of the last echo passed over behind it: the watermark once
    /// the push is acknowledged.
    pub(super) last_first: Option<SequencePosition>,
    /// The events of the echoes passed over between and behind `groups`, to
    /// forget once the watermark is past them.
    pub(super) passed: Vec<EventId>,
    /// [`Page::bounded`].
    bounded: bool,
}

impl Run {
    /// Takes the page's groups while the peer's limits admit them, stopping at
    /// the first that does not fit rather than skipping it: the watermark is a
    /// prefix, and a group left behind with a later one pushed could never be
    /// confirmed (I-6). A first group that does not fit at all is taken
    /// alone, so the peer refuses it and says why (SY-36).
    ///
    /// A group `echoes` holds is passed over and leaves no gap in that prefix:
    /// the far side sent it (SY-27, ADR-0130).
    ///
    /// The page is never re-cut: a group goes whole or not at all.
    pub(super) fn gather(page: Page, limits: &PeerLimits, echoes: &Echoes) -> Self {
        let mut run = Self {
            groups: Vec::with_capacity(page.groups.len()),
            events: 0,
            left: 0,
            last_first: None,
            passed: Vec::new(),
            bounded: page.bounded,
        };
        let mut budget = PullBatchLimit::from(limits);
        let mut open = true;
        for group in page.groups {
            let first = group.first();
            if open && echoes.hold(group.events()) {
                run.last_first = Some(first);
                run.passed
                    .extend(group.events().iter().map(|event| event.id));
                continue;
            }
            let wire = EventGroup::from(group);
            let fits = budget.admits(&wire);
            if open && (fits || run.groups.is_empty()) {
                budget.charge(&wire);
                run.events = run.events.saturating_add(wire.events.len());
                run.last_first = Some(first);
                run.groups.push(wire);
                open = fits;
            } else {
                open = false;
                run.left = run.left.saturating_add(wire.events.len());
            }
        }
        run
    }

    /// `count` as exact, or as a lower bound when the page may not have
    /// reached the end of the local log.
    pub(super) const fn pending(&self, count: usize) -> Pending {
        if self.bounded {
            Pending::AtLeast(count)
        } else {
            Pending::Exactly(count)
        }
    }
}
