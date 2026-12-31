//! Neither runner turns a rebuild in progress into a live view (PS-24, #596).
//!
//! Both runners commit `Authority::Live`, so one that resumed a
//! `Checkpoint::Rebuilding` would mark a half-built read model ready to serve
//! after its first chunk. Each refuses it instead, having written nothing,
//! and the caller that started the rebuild is the one that ends it.

use happenstance::{
    Authority, Checkpoint, EventStore, Json, MemoryEventStore, Progressed, Projection,
    ProjectionError, ProjectionStore, SequencePosition, ViewError, checkpoint_id, run_fan_out,
    run_projection, source_checkpoint_id,
};
use happenstance_testkit::{RecordingProjectionStore, block_on};

use crate::support::{Shard, checkpoint_of, chunk, part};

/// Three parts, and where the first of them landed.
async fn three_parts() -> (MemoryEventStore, SequencePosition) {
    let events = MemoryEventStore::new();
    let first = EventStore::append(&events, &[part("VIN1")], None)
        .await
        .expect("the first part appends");
    EventStore::append(&events, &[part("VIN2"), part("VIN3")], None)
        .await
        .expect("the rest append");
    (events, first)
}

/// Commits `view`'s first row by hand, under `authority`.
async fn commit_first(
    models: &RecordingProjectionStore,
    view: &Shard,
    through: SequencePosition,
    authority: Authority,
) {
    let key = checkpoint_id(view).expect("a derivable id");
    let mut batch = models.begin().await.expect("a buffered begin");
    batch.write(format!("{}:VIN1", view.id()), 1);
    models
        .commit(batch, &key, through, authority)
        .await
        .expect("the hand-written chunk commits");
}

#[test]
fn run_projection_refuses_a_rebuild_in_progress() {
    block_on(async {
        let (events, first) = three_parts().await;
        let models = RecordingProjectionStore::new();
        let mut view = Shard::new("solo");
        commit_first(&models, &view, first, Authority::Rebuilding).await;
        let calls = models.calls().len();

        let error = run_projection((&events).into(), &models, &mut view, &Json, chunk(1))
            .await
            .expect_err("a rebuild in progress is not the runner's to finish");

        let key = checkpoint_id(&view).expect("a derivable id");
        assert!(
            matches!(
                &error,
                ProjectionError::Rebuilding { checkpoint, through }
                    if *checkpoint == key && *through == first
            ),
            "{error:?}"
        );
        assert_eq!(error.progress(), Progressed::default());
        assert_eq!(error.position(), None);
        assert_eq!(view.applied, 0);
        assert_eq!(
            checkpoint_of(&models, &view).await,
            Checkpoint::Rebuilding { through: first }
        );
        // Not pinned either: this run cannot know which store the rebuild
        // read, and a pin would record its own as the answer.
        let pin = source_checkpoint_id(&view).expect("a derivable id");
        assert_eq!(
            models.checkpoint(&pin).await.expect("readable"),
            Checkpoint::NeverRun
        );
        assert_eq!(models.calls().len(), calls, "the refused run wrote");
    });
}

/// The refusal stops that view alone, and the view beside it runs.
#[test]
fn run_fan_out_refuses_a_rebuild_in_progress_in_that_view_alone() {
    block_on(async {
        let (events, first) = three_parts().await;
        let models = RecordingProjectionStore::new();
        let mut views = [Shard::new("rebuilding"), Shard::new("fresh")];
        commit_first(&models, &views[0], first, Authority::Rebuilding).await;

        let fan = run_fan_out((&events).into(), &models, &mut views, &Json, chunk(1)).await;

        assert!(fan.read.is_none(), "the memory read failed");
        assert!(
            matches!(
                &fan.views[0],
                Err(ViewError::Stopped(ProjectionError::Rebuilding { through, .. }))
                    if *through == first
            ),
            "{:?}",
            fan.views[0]
        );
        assert_eq!(views[0].applied, 0);
        assert_eq!(
            checkpoint_of(&models, &views[0]).await,
            Checkpoint::Rebuilding { through: first }
        );
        let fresh = fan.views[1].as_ref().expect("the fresh view runs");
        assert_eq!(fresh.applied, 3);
    });
}

/// The documented remedy, executed: the caller declares the rebuild finished
/// with an empty commit at the same position, and the runner resumes from it.
#[test]
fn a_rebuild_its_caller_marks_live_is_resumed() {
    block_on(async {
        let (events, first) = three_parts().await;
        let models = RecordingProjectionStore::new();
        let mut view = Shard::new("solo");
        commit_first(&models, &view, first, Authority::Rebuilding).await;

        let key = checkpoint_id(&view).expect("a derivable id");
        let empty = models.begin().await.expect("a buffered begin");
        models
            .commit(empty, &key, first, Authority::Live)
            .await
            .expect("the promotion commits");
        let resumed = run_projection((&events).into(), &models, &mut view, &Json, chunk(8))
            .await
            .expect("the run reaches the end");

        assert_eq!(resumed.applied, 2, "the rebuilt event was applied again");
        assert_eq!(resumed.through, events.last_position());
    });
}
