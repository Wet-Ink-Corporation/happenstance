//! A fan-out on a threaded executor asks a view for `Send`, and no more.
//!
//! `&mut P` may cross an await with `P: Send`. `&P` would need `P: Sync`, so a
//! runner that walks its views by shared reference while it commits would stop
//! a view with a `Cell` in it from being spawned, and nothing else would fail.

use core::cell::Cell;

use happenstance::{
    Delivered, EventStore, Json, MemoryEventStore, MemoryProjectionBatch, MemoryProjectionStore,
    MemoryProjectionStoreError, Projection, ProjectionId, Tags, run_fan_out,
};

use crate::support::{Part, chunk, part};

/// `Send`, and not `Sync`, because of the `Cell`.
struct Counting {
    id: ProjectionId,
    scope: Tags,
    applied: Cell<u8>,
}

impl Projection for Counting {
    type Event = Part;
    type Store = MemoryProjectionStore;
    type Error = MemoryProjectionStoreError;

    fn id(&self) -> &ProjectionId {
        &self.id
    }

    fn scope(&self) -> &Tags {
        &self.scope
    }

    async fn apply(
        &mut self,
        event: Delivered<Part>,
        batch: &mut MemoryProjectionBatch,
    ) -> Result<(), MemoryProjectionStoreError> {
        self.applied.set(self.applied.get().saturating_add(1));
        batch.write(event.id().to_string(), 1);
        Ok(())
    }
}

#[tokio::test]
async fn a_view_that_is_not_sync_can_be_spawned() {
    let events = MemoryEventStore::new();
    EventStore::append(&events, &[part("vin-1")], None)
        .await
        .expect("a memory append");

    let applied = tokio::spawn(async move {
        let models = MemoryProjectionStore::new();
        let mut views = [Counting {
            id: ProjectionId::from_static("counting"),
            scope: Tags::empty(),
            applied: Cell::new(0),
        }];
        let fan = run_fan_out((&events).into(), &models, &mut views, &Json, chunk(8)).await;
        assert!(fan.views.iter().all(Result::is_ok));
        views[0].applied.get()
    })
    .await
    .expect("the run finishes");
    assert_eq!(applied, 1);
}
