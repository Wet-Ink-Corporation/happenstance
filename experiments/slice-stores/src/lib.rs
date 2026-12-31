//! Can a device hold part of a log without changing the sync contract?
//!
//! The hub keeps the whole log. For each part someone may hold, it also keeps a
//! *slice store*: an ordinary store, fed by an ordinary [`Edge`] that reads the
//! hub through [`Slice`]. A device then syncs the whole of the slice store, so
//! SY-27 is met as written.
//!
//! [`Edge`]: happenstance_sync::runner::Edge

use core::num::NonZeroUsize;
use std::sync::Arc;

use happenstance_core::{
    AppendCondition, AppendError, Event, MemoryStoreError, Query, SendEventStore, SequencePosition,
    SequencedEvent, StoreId, Tag,
};
use happenstance_sync::write_group::GroupOrderError;
use happenstance_sync::{
    EventGroup, GroupPage, IngestError, IngestGroup, Ingested, MemoryIngestStore, SendIngestStore,
    SendWriteGroupStore, Waiting, Watermark, WriteGroup,
};

/// One store and every handle onto it.
///
/// `Arc` because a peer owns its store and a test reads it from outside.
#[derive(Debug, Clone, Default)]
pub struct Store(Arc<MemoryIngestStore>);

impl Store {
    /// Appends `events`, guarded by `condition`.
    ///
    /// # Errors
    ///
    /// The store's refusal.
    pub async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<MemoryStoreError>> {
        SendEventStore::append(&*self.0, events, condition).await
    }

    /// Everything the store holds.
    #[must_use]
    pub fn log(&self) -> Vec<SequencedEvent> {
        self.0.snapshot()
    }
}

impl SendWriteGroupStore for Store {
    type Error = GroupOrderError;

    async fn read_groups(
        &self,
        after: Option<SequencePosition>,
        max_events: NonZeroUsize,
    ) -> Result<GroupPage, Self::Error> {
        SendWriteGroupStore::read_groups(&*self.0, after, max_events).await
    }
}

impl SendIngestStore for Store {
    type Error = MemoryStoreError;

    async fn store_id(&self) -> Result<StoreId, Self::Error> {
        SendIngestStore::store_id(&*self.0).await
    }

    async fn ingest(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<Self::Error>> {
        SendIngestStore::ingest(&*self.0, groups).await
    }

    async fn watermark(&self) -> Result<Watermark, Self::Error> {
        SendIngestStore::watermark(&*self.0).await
    }
}

/// The hub's log, seen through one tag: reads only the writes that are wholly
/// inside the slice, and ingests into the hub itself.
///
/// The hub's operator chooses the tag. No query comes from a device, so there
/// is nothing here for SY-29 to bound.
#[derive(Debug, Clone)]
pub struct Slice {
    hub: Store,
    tag: Tag,
    since: Option<SequencePosition>,
}

impl Slice {
    /// The writes of `hub` whose every event carries `tag`.
    #[must_use]
    pub const fn new(hub: Store, tag: Tag) -> Self {
        Self {
            hub,
            tag,
            since: None,
        }
    }

    /// The same, leaving out every write at or below `position`.
    #[must_use]
    pub const fn since(mut self, position: SequencePosition) -> Self {
        self.since = Some(position);
        self
    }

    /// `group` as the slice shows it, or `None` if it is outside.
    ///
    /// A write is one unit (SY-30), so one with an event outside the slice is
    /// left out whole. A guard is a query, and its tags can name what the slice
    /// must not show, so such a guard is dropped and its events stay.
    fn shown(&self, group: WriteGroup) -> Option<WriteGroup> {
        let inside = group
            .events()
            .iter()
            .all(|event| event.event.tags().contains(&self.tag));
        let covered = group.guard().is_none_or(|guard| {
            guard
                .guards()
                .iter()
                .all(|clause| self.covers(&clause.query))
        });
        if !inside || covered {
            return inside.then_some(group);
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

impl SendWriteGroupStore for Slice {
    type Error = GroupOrderError;

    /// Reads on past the writes it leaves out, so an empty page means the hub's
    /// log ends here and never that a page held nothing of the slice's.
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
            let ended = page.groups.is_empty();
            for group in page.groups {
                cursor = Some(group.first());
                if let Some(group) = self.shown(group) {
                    events = events.saturating_add(group.events().len());
                    held.push(group);
                }
                if events >= max_events.get() {
                    return Ok(GroupPage::new(held, Waiting::Unknown));
                }
            }
            if ended {
                return Ok(GroupPage::new(held, Waiting::Nothing));
            }
        }
    }
}

impl SendIngestStore for Slice {
    type Error = MemoryStoreError;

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
