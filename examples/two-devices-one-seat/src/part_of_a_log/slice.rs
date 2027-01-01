//! The hub's log, seen through one tag.

use core::num::NonZeroUsize;

use happenstance::{Query, SequencePosition, StoreId, Tag};
use happenstance_sync::{
    EventGroup, GroupPage, IngestError, IngestGroup, IngestStore, Ingested, Waiting, Watermark,
    WriteGroup, WriteGroupStore,
};

/// A view of `hub` that reads only the writes wholly inside one slice, and
/// ingests into the hub itself.
///
/// The hub's own edge syncs this view with the slice store: what the slice may
/// hold goes out, and what devices pushed to it comes back in. The hub's
/// operator chooses the tag. No device sends a query.
///
/// Generic over the hub, and it implements the two ports without `Send`,
/// because that is the weaker promise: a hub on a Durable Object, which is not
/// `Send`, can be sliced by the same code.
#[derive(Debug, Clone)]
pub struct Slice<H> {
    hub: H,
    tag: Tag,
    since: Option<SequencePosition>,
}

impl<H> Slice<H> {
    /// The writes of `hub` whose every event carries `tag`.
    ///
    /// Takes the hub by value: a `SqliteEventStore` is a handle onto one file,
    /// so the caller keeps a clone and both read the same log.
    pub const fn new(hub: H, tag: Tag) -> Self {
        Self {
            hub,
            tag,
            since: None,
        }
    }

    /// The same, leaving out every write at or below `position` in the hub.
    #[must_use]
    pub const fn since(mut self, position: SequencePosition) -> Self {
        self.since = Some(position);
        self
    }

    /// `group` as the slice shows it, or `None` if it is outside.
    ///
    /// A write is one unit, so one event outside keeps the whole write out. A
    /// guard is a query, and its tags can name what the slice must not show, so
    /// a guard that reaches outside is dropped and its events stay.
    fn shown(&self, group: WriteGroup) -> Option<WriteGroup> {
        if !group
            .events()
            .iter()
            .all(|event| event.event.tags().contains(&self.tag))
        {
            return None;
        }
        let covered = group.guard().is_none_or(|guard| {
            guard
                .guards()
                .iter()
                .all(|clause| self.covers(&clause.query))
        });
        if covered {
            return Some(group);
        }
        let first = group.first();
        let mut events = EventGroup::from(group).events.into_iter();
        let mut bare = WriteGroup::new(first, None, events.next()?);
        events.for_each(|event| bare.push(event));
        Some(bare)
    }

    /// Whether `query` can only select events inside the slice.
    fn covers(&self, query: &Query) -> bool {
        query
            .items()
            .is_some_and(|items| items.iter().all(|item| item.tags().contains(&self.tag)))
    }
}

impl<H: WriteGroupStore> WriteGroupStore for Slice<H> {
    type Error = H::Error;

    /// Reads on past the writes it leaves out. An edge takes an empty page for
    /// the end of the log, so a page that held nothing of the slice's must
    /// never be handed over as one.
    async fn read_groups(
        &self,
        after: Option<SequencePosition>,
        max_events: NonZeroUsize,
    ) -> Result<GroupPage, Self::Error> {
        let mut cursor = after.max(self.since);
        let mut held = Vec::new();
        let mut events = 0_usize;
        loop {
            let page = self.hub.read_groups(cursor, max_events).await?;
            let Some(last) = page.groups.last().map(WriteGroup::first) else {
                return Ok(GroupPage::new(held, Waiting::Nothing));
            };
            for group in page
                .groups
                .into_iter()
                .filter_map(|group| self.shown(group))
            {
                events = events.saturating_add(group.events().len());
                // The port's rule: a page stops before the write that would
                // take it over, and a first write always goes.
                if events > max_events.get() && !held.is_empty() {
                    return Ok(GroupPage::new(held, Waiting::Unknown));
                }
                held.push(group);
            }
            if page.waiting == Waiting::Nothing {
                return Ok(GroupPage::new(held, Waiting::Nothing));
            }
            cursor = Some(last);
        }
    }
}

impl<H: IngestStore> IngestStore for Slice<H> {
    type Error = H::Error;

    async fn store_id(&self) -> Result<StoreId, Self::Error> {
        self.hub.store_id().await
    }

    async fn ingest(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<Self::Error>> {
        self.hub.ingest(groups).await
    }

    async fn watermark(&self) -> Result<Watermark, Self::Error> {
        self.hub.watermark().await
    }
}
