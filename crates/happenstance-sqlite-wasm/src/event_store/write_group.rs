//! The log read back in the writes that made it: `happenstance-sync`'s
//! [`WriteGroupStore`], which a sync pushes from.

use std::num::NonZeroUsize;

use happenstance_core::SequencePosition;
use happenstance_core::bytes::Bytes;
use happenstance_sync::write_group::{GroupPageBuilder, decode_guard};
use happenstance_sync::{GroupPage, ReplicatedEvent, Waiting, WriteGroupStore};
use rusqlite::Connection;

use super::{BrowserEventStore, check_lowest};
use crate::error::BrowserEventStoreError;
use crate::row;

/// The most bytes one page holds, unless its first write alone is larger. The
/// caller counts events and not bytes, and a page of the largest events would
/// otherwise be a gigabyte.
const PAGE_BYTES: usize = 8 * BrowserEventStore::MAX_EVENT_DATA_LEN;

/// The events of every write that starts above a position, in order.
///
/// The first condition is the one SQLite can seek on. The second leaves out the
/// rest of the write that starts at that position. `happenstance-sqlite` before
/// its second schema version did not say which events were written together, and
/// each of those counts as a write of its own.
fn page_sql() -> String {
    format!(
        "SELECT {}, coalesce(write_group, position), group_guard FROM event \
         WHERE position > ?1 AND coalesce(write_group, position) > ?1 ORDER BY position",
        row::COLUMNS
    )
}

impl WriteGroupStore for BrowserEventStore {
    type Error = BrowserEventStoreError;

    async fn read_groups(
        &self,
        after: Option<SequencePosition>,
        max_events: NonZeroUsize,
    ) -> Result<GroupPage, Self::Error> {
        self.with(|connection| read_page(connection, after, max_events))
    }
}

fn read_page(
    connection: &Connection,
    after: Option<SequencePosition>,
    max_events: NonZeroUsize,
) -> Result<GroupPage, BrowserEventStoreError> {
    check_lowest(connection)?;
    let mut statement = connection.prepare(&page_sql())?;
    let mut rows = statement.query([after.map_or(0, row::stored)])?;
    let mut page = GroupPageBuilder::new(max_events);
    let mut bytes = 0_usize;
    let mut page_starts = None;
    while let Some(row) = rows.next()? {
        let stored = row::to_event(row)?;
        let first = row::position(row.get(8)?)?;
        // The guard is on a write's first event only.
        let guard: Option<Vec<u8>> = row.get(9)?;
        let guard = guard.filter(|_| stored.position == first);
        bytes = bytes
            .saturating_add(held_bytes(&stored.event))
            .saturating_add(guard.as_ref().map_or(0, Vec::len));
        let guard = guard
            .map(|guard| decode_guard(&guard))
            .transpose()
            .map_err(|source| BrowserEventStoreError::StoredGuard { first, source })?;

        let page_starts = *page_starts.get_or_insert(first);
        let event = ReplicatedEvent::new(stored.id, stored.recorded_at, stored.event);
        if page.offer(first, guard, event).is_break() {
            return Ok(page.finish(Waiting::Unknown)?);
        }
        if first != page_starts && bytes > PAGE_BYTES {
            let mut page = page.finish(Waiting::Unknown)?;
            // The write this event belongs to has not been read to its end, so
            // the next page has it, whole.
            page.groups.pop_if(|group| group.first() == first);
            return Ok(page);
        }
    }
    Ok(page.finish(Waiting::Nothing)?)
}

/// What an event adds to a page. Its tags can be larger than its payload.
fn held_bytes(event: &happenstance_core::Event) -> usize {
    let tags: usize = event.tags().iter().map(|tag| tag.as_str().len()).sum();
    event.data().len() + event.metadata().map_or(0, Bytes::len) + tags
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use happenstance_core::{
        AppendCondition, Event, EventId, EventStore, Query, QueryItem, RecordedAt,
        SequencePosition, StoreId,
    };
    use happenstance_sync::{
        GroupPage, IngestGroup, IngestStore, ReplicatedEvent, Waiting, WriteGroup, WriteGroupStore,
    };
    use happenstance_testkit::block_on;

    use super::{PAGE_BYTES, page_sql};
    use crate::{BrowserEventStore, BrowserEventStoreError};

    const MANY: NonZeroUsize = NonZeroUsize::MIN.saturating_add(999);

    fn append(store: &BrowserEventStore, events: usize, size: usize) {
        let event = Event::new("Written", vec![b'x'; size]).expect("a short type is valid");
        block_on(store.append(&vec![event; events], None)).expect("the append lands");
    }

    fn execute(store: &BrowserEventStore, sql: &str) {
        store
            .with(|connection| Ok(connection.execute_batch(sql)?))
            .expect("the statement runs");
    }

    /// How many events each write on a page has.
    fn sizes(page: &GroupPage) -> Vec<usize> {
        page.groups
            .iter()
            .map(|group| group.events().len())
            .collect()
    }

    /// Rejects a page counted in events only, which would answer all ten, and
    /// one that answers the part of a write it had read, or never answers a
    /// write larger than a page.
    #[test]
    fn a_page_ends_at_its_bytes_and_never_inside_a_write() {
        let store = BrowserEventStore::open_in_memory().expect("the store opens");
        let most = BrowserEventStore::MAX_EVENT_DATA_LEN;
        for _ in 0..7 {
            append(&store, 1, most);
        }
        append(&store, 10, most);
        append(&store, 1, 1);

        let first = block_on(store.read_groups(None, MANY)).expect("the page reads");
        assert_eq!(sizes(&first), [1; 7]);
        assert_eq!(first.waiting, Waiting::Unknown);

        let after = first.groups.last().map(WriteGroup::first);
        let second = block_on(store.read_groups(after, MANY)).expect("the page reads");
        assert_eq!(sizes(&second), [10]);
        assert!(
            second
                .groups
                .iter()
                .map(WriteGroup::payload_len)
                .sum::<usize>()
                > PAGE_BYTES
        );
        assert_eq!(second.waiting, Waiting::Unknown);

        let after = second.groups.last().map(WriteGroup::first);
        let third = block_on(store.read_groups(after, MANY)).expect("the page reads");
        assert_eq!(sizes(&third), [1]);
        assert_eq!(third.waiting, Waiting::Nothing);
    }

    /// Rejects a read that takes a missing write group for a failure, or joins
    /// the events without one: nothing says they were one write.
    #[test]
    fn an_event_from_before_write_groups_is_a_write_of_its_own() {
        let store = BrowserEventStore::open_in_memory().expect("the store opens");
        append(&store, 2, 1);
        execute(&store, "UPDATE event SET write_group = NULL");
        append(&store, 2, 1);

        let page = block_on(store.read_groups(None, MANY)).expect("the page reads");

        assert_eq!(sizes(&page), [1, 1, 2]);
    }

    /// Rejects a read that passes over a guard it does not know and sends the
    /// events on without it.
    #[test]
    fn a_guard_it_cannot_read_stops_the_read() {
        let store = BrowserEventStore::open_in_memory().expect("the store opens");
        append(&store, 1, 1);
        execute(&store, "UPDATE event SET group_guard = X'09'");

        assert!(matches!(
            block_on(store.read_groups(None, MANY)),
            Err(BrowserEventStoreError::StoredGuard { .. })
        ));
    }

    /// Rejects a page that counts only its events. A guard can be far larger than
    /// the one event it is for, and ten of these are 10 MB.
    #[test]
    fn a_page_counts_its_guards_too() {
        let store = BrowserEventStore::open_in_memory().expect("the store opens");
        let items = (0..5_000).map(|item| {
            let name = format!("{item:0>200}");
            QueryItem::of_types([name]).expect("a type this long is valid")
        });
        let query = Query::from_items(items).expect("there are items");
        let guard = AppendCondition::new(query);
        for position in 1..=10 {
            let position = SequencePosition::new(position).expect("not zero");
            let shipped = ReplicatedEvent::new(
                EventId::new(StoreId::from_bytes([0xA7; 16]), position),
                RecordedAt::from_millis(1),
                Event::new("Shipped", Vec::new()).expect("a short type is valid"),
            );
            let group = [shipped];
            block_on(store.ingest(&[IngestGroup::new(&group, &[]).with_guard(Some(&guard))]))
                .expect("the group lands");
        }

        let page = block_on(store.read_groups(None, MANY)).expect("the page reads");

        assert!(
            (1..10).contains(&page.groups.len()),
            "{} groups",
            page.groups.len()
        );
        assert_eq!(page.waiting, Waiting::Unknown);
    }

    /// Rejects a read that starts at 1 and never says that it passed over an
    /// event below it.
    #[test]
    fn an_event_below_the_first_position_stops_the_read() {
        let store = BrowserEventStore::open_in_memory().expect("the store opens");
        append(&store, 2, 1);
        execute(&store, "UPDATE event SET position = -1 WHERE position = 1");

        assert!(matches!(
            block_on(store.read_groups(None, MANY)),
            Err(BrowserEventStoreError::InvalidPosition(-1))
        ));
    }

    /// Rejects a filter on the write group alone, which no index serves.
    #[test]
    fn the_read_seeks_on_the_position_and_does_not_sort() {
        let store = BrowserEventStore::open_in_memory().expect("the store opens");
        let steps: Vec<String> = store
            .with(|connection| {
                let mut plan = connection.prepare(&format!("EXPLAIN QUERY PLAN {}", page_sql()))?;
                let steps = plan.query_map([0], |row| row.get(3))?;
                Ok(steps.collect::<Result<_, _>>()?)
            })
            .expect("the plan reads");

        assert!(
            steps.iter().any(|step| step.contains("PRIMARY KEY")),
            "{steps:?}"
        );
        assert!(
            !steps.iter().any(|step| step.contains("TEMP B-TREE")),
            "{steps:?}"
        );
    }
}
