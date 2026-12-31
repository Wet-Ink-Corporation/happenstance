//! A run stops when its projection's query is not the one its name was last
//! run with (PS-42, #597).
//!
//! PS-25 gives the changed query a checkpoint of its own, which reads as a
//! first run, so a runner that looks no further replays the log onto the rows
//! the old query built. Each runner stops there instead, having applied
//! nothing, and the caller's reset is what starts the rebuild.
//!
//! `Shard` writes a running count, so a replay onto old rows leaves different
//! values, and a view whose shard changed is the changed query.

use happenstance::{
    Authority, Checkpoint, EventStore, Json, MemoryEventStore, Progressed, ProjectionError,
    ProjectionStore, ViewError, checkpoint_id, query_checkpoint_id, run_fan_out, run_projection,
    source_checkpoint_id,
};
use happenstance_core::ProjectionProbe;
use happenstance_testkit::{RecordingProjectionStore, block_on};

use crate::support::{Instrumented, Shard, checkpoint_of, chunk, part_in};

/// Two parts in shard 0, then one in shard 1.
async fn two_shards() -> MemoryEventStore {
    let events = MemoryEventStore::new();
    EventStore::append(
        &events,
        &[part_in("VIN1", 0), part_in("VIN2", 0), part_in("VIN3", 1)],
        None,
    )
    .await
    .expect("the parts append");
    events
}

/// What `view`'s query record reads.
async fn record_of(models: &RecordingProjectionStore, view: &Shard) -> Checkpoint {
    let record = query_checkpoint_id(view).expect("a derivable id");
    models.checkpoint(&record).await.expect("readable")
}

/// The documented way out: this query's own checkpoint, then the record with
/// the view's rows.
async fn start_again(models: &RecordingProjectionStore, view: &Shard) {
    let key = checkpoint_id(view).expect("a derivable id");
    let empty = models.begin().await.expect("a buffered begin");
    models.reset(empty, &key).await.expect("the key resets");

    let record = query_checkpoint_id(view).expect("a derivable id");
    let mut rows = models.begin().await.expect("a buffered begin");
    models
        .probe_delete_all(&mut rows)
        .await
        .expect("the rows clear");
    models
        .reset(rows, &record)
        .await
        .expect("the record resets with the rows");
}

/// PS-42's rule. Rejects every runner before it, which finds `NeverRun` under
/// the changed query's id and replays onto the old rows.
#[test]
fn a_changed_query_stops_the_run() {
    block_on(async {
        let events =
            Instrumented::seeded(&[part_in("VIN1", 0), part_in("VIN2", 0), part_in("VIN3", 1)])
                .await;
        let models = RecordingProjectionStore::new();
        let mut narrow = Shard::new("parts").in_shard(0);
        let _first = run_projection(events.source(), &models, &mut narrow, &Json, chunk(8))
            .await
            .expect("the first query runs");
        let narrow_before = checkpoint_of(&models, &narrow).await;
        let record_before = record_of(&models, &narrow).await;
        let calls = models.calls().len();
        let reads = events.reads();

        let mut wide = Shard::new("parts");
        let error = run_projection(events.source(), &models, &mut wide, &Json, chunk(8))
            .await
            .expect_err("the query changed under the name");
        assert_eq!(events.reads(), reads, "the refused run read events");

        let record = query_checkpoint_id(&wide).expect("a derivable id");
        let ProjectionError::QueryChanged {
            record: named,
            recorded,
            found,
        } = &error
        else {
            panic!("expected QueryChanged, got {error:?}");
        };
        assert_eq!(*named, record);
        assert_ne!(recorded, found);
        assert_eq!(error.progress(), Progressed::default());
        assert_eq!(error.position(), None);
        assert_eq!(wide.applied, 0);
        assert_eq!(models.calls().len(), calls, "the refused run wrote");
        assert_eq!(models.get("parts:VIN1"), Some(1));
        assert_eq!(models.get("parts:VIN3"), None);
        assert_eq!(checkpoint_of(&models, &narrow).await, narrow_before);
        assert_eq!(checkpoint_of(&models, &wide).await, Checkpoint::NeverRun);
        assert_eq!(record_of(&models, &wide).await, record_before);
    });
}

/// The refusal stops that view alone, and the view beside it runs.
#[test]
fn a_changed_query_stops_that_view_alone_in_a_fan_out() {
    block_on(async {
        let events = two_shards().await;
        let models = RecordingProjectionStore::new();
        let mut before = [Shard::new("changed").in_shard(0)];
        let first = run_fan_out((&events).into(), &models, &mut before, &Json, chunk(8)).await;
        assert!(first.views[0].is_ok(), "{:?}", first.views[0]);
        let old_checkpoint = checkpoint_of(&models, &before[0]).await;
        let old_record = record_of(&models, &before[0]).await;

        let mut views = [Shard::new("changed"), Shard::new("beside")];
        let fan = run_fan_out((&events).into(), &models, &mut views, &Json, chunk(8)).await;

        assert!(
            matches!(
                &fan.views[0],
                Err(ViewError::Stopped(ProjectionError::QueryChanged { .. }))
            ),
            "{:?}",
            fan.views[0]
        );
        assert_eq!(views[0].applied, 0);
        assert_eq!(models.get("changed:VIN2"), Some(2), "the old rows stand");
        assert_eq!(models.get("changed:VIN3"), None);
        assert_eq!(checkpoint_of(&models, &before[0]).await, old_checkpoint);
        assert_eq!(
            checkpoint_of(&models, &views[0]).await,
            Checkpoint::NeverRun
        );
        assert_eq!(record_of(&models, &views[0]).await, old_record);
        let beside = fan.views[1].as_ref().expect("the other view runs");
        assert_eq!(beside.applied, 3);
    });
}

/// The way out builds the view from the start, once.
#[test]
fn a_view_started_again_holds_what_its_new_query_selects() {
    block_on(async {
        let events = two_shards().await;
        let models = RecordingProjectionStore::new();
        let mut narrow = Shard::new("parts").in_shard(0);
        let _first = run_projection((&events).into(), &models, &mut narrow, &Json, chunk(8))
            .await
            .expect("the first query runs");

        let mut wide = Shard::new("parts");
        start_again(&models, &wide).await;
        let rebuilt = run_projection((&events).into(), &models, &mut wide, &Json, chunk(8))
            .await
            .expect("the new query runs");
        let resumed = run_projection((&events).into(), &models, &mut wide, &Json, chunk(8))
            .await
            .expect("and is the recorded one now");

        assert_eq!(rebuilt.applied, 3);
        assert_eq!(resumed.applied, 0);
        assert_eq!(models.get("parts:VIN3"), Some(3));
    });
}

/// Going back to an earlier query finds that query's old checkpoint still
/// there. Rejects a way out that resets the record alone: the run would resume
/// past the whole log over an empty view.
#[test]
fn going_back_to_an_earlier_query_rebuilds_too() {
    block_on(async {
        let events = two_shards().await;
        let models = RecordingProjectionStore::new();
        for in_shard_zero in [true, false, true] {
            let mut view = Shard::new("parts");
            let expected = if in_shard_zero {
                view = view.in_shard(0);
                2
            } else {
                3
            };
            start_again(&models, &view).await;
            let done = run_projection((&events).into(), &models, &mut view, &Json, chunk(8))
                .await
                .expect("a view started again runs");
            assert_eq!(done.applied, expected);
        }
        assert_eq!(models.get("parts:VIN2"), Some(2));
        assert_eq!(models.get("parts:VIN3"), None);
    });
}

/// The documented rename: `from`'s place goes to `to`, and `from` is marked
/// so that no build resumes under it.
async fn carry_place(models: &RecordingProjectionStore, from: &Shard, to: &Shard) {
    let Checkpoint::Live { through } = checkpoint_of(models, from).await else {
        panic!("only a finished view is renamed");
    };
    for (view, authority) in [(to, Authority::Live), (from, Authority::Rebuilding)] {
        let key = checkpoint_id(view).expect("a derivable id");
        let empty = models.begin().await.expect("a buffered begin");
        models
            .commit(empty, &key, through, authority)
            .await
            .expect("the place commits");
    }
}

/// A renamed view carries on, a returning old build is stopped, and a rollback
/// carries on again.
///
/// Rejects a rename that leaves the old name's checkpoint live: nothing
/// compares two names, so the old build applies what the new one already has
/// and answers `Ok`. In an application both write the same rows; here each
/// name has its own, so the test counts what each run applied.
#[test]
fn a_renamed_view_stops_the_old_name_until_its_place_is_carried_back() {
    block_on(async {
        let events = two_shards().await;
        let models = RecordingProjectionStore::new();
        let mut old = Shard::new("parts");
        let _first = run_projection((&events).into(), &models, &mut old, &Json, chunk(8))
            .await
            .expect("the first run");

        let mut renamed = Shard::new("parts_south");
        carry_place(&models, &old, &renamed).await;
        EventStore::append(&events, &[part_in("VIN4", 1)], None)
            .await
            .expect("another part");
        let carried = run_projection((&events).into(), &models, &mut renamed, &Json, chunk(8))
            .await
            .expect("the new name runs");
        let returned = run_projection((&events).into(), &models, &mut old, &Json, chunk(8))
            .await
            .expect_err("the old name was retired");
        carry_place(&models, &renamed, &old).await;
        let rolled_back = run_projection((&events).into(), &models, &mut old, &Json, chunk(8))
            .await
            .expect("the old name has its place again");

        assert_eq!(carried.applied, 1, "only the event the old name never saw");
        assert!(
            matches!(returned, ProjectionError::Rebuilding { .. }),
            "{returned:?}"
        );
        assert_eq!(rolled_back.applied, 0, "nothing twice");
    });
}

/// A view an earlier release built has no record. Its first run writes one and
/// resumes. Rejects a runner that treats a missing record as a change, which
/// would stop every view on the day of the upgrade.
#[test]
fn a_view_without_a_record_is_adopted() {
    block_on(async {
        let events = two_shards().await;
        let models = RecordingProjectionStore::new();
        let mut view = Shard::new("parts");
        let _first = run_projection((&events).into(), &models, &mut view, &Json, chunk(8))
            .await
            .expect("the first run");
        let recorded = record_of(&models, &view).await;
        let record = query_checkpoint_id(&view).expect("a derivable id");
        let empty = models.begin().await.expect("a buffered begin");
        models
            .reset(empty, &record)
            .await
            .expect("as an earlier release left it");

        let resumed = run_projection((&events).into(), &models, &mut view, &Json, chunk(8))
            .await
            .expect("an unrecorded view is adopted");

        assert_eq!(resumed.applied, 0, "resumed, not rebuilt");
        assert_ne!(recorded, Checkpoint::NeverRun);
        assert_eq!(record_of(&models, &view).await, recorded);
    });
}

/// A run stopped by another check records nothing: a rebuild somebody else is
/// running, and a store the view was not built from.
#[test]
fn a_run_stopped_for_another_reason_records_no_query() {
    block_on(async {
        let events = two_shards().await;
        let snapshot = events.snapshot();
        let first = snapshot.first().expect("three parts landed").position;

        let models = RecordingProjectionStore::new();
        let mut view = Shard::new("rebuilding");
        let key = checkpoint_id(&view).expect("a derivable id");
        let empty = models.begin().await.expect("a buffered begin");
        models
            .commit(empty, &key, first, Authority::Rebuilding)
            .await
            .expect("a rebuild is recorded");
        let error = run_projection((&events).into(), &models, &mut view, &Json, chunk(8))
            .await
            .expect_err("a rebuild in progress");
        assert!(
            matches!(error, ProjectionError::Rebuilding { .. }),
            "{error:?}"
        );
        assert_eq!(record_of(&models, &view).await, Checkpoint::NeverRun);

        let mut moved = Shard::new("moved");
        let _first = run_projection((&events).into(), &models, &mut moved, &Json, chunk(8))
            .await
            .expect("the first run");
        let record = query_checkpoint_id(&moved).expect("a derivable id");
        let empty = models.begin().await.expect("a buffered begin");
        models.reset(empty, &record).await.expect("resets");
        let other = two_shards().await;
        let error = run_projection((&other).into(), &models, &mut moved, &Json, chunk(8))
            .await
            .expect_err("another store");
        assert!(
            matches!(error, ProjectionError::SourceChanged { .. }),
            "{error:?}"
        );
        assert_eq!(record_of(&models, &moved).await, Checkpoint::NeverRun);
    });
}

/// A failure to write the record stops the run before anything is read, and
/// nothing is pinned either.
#[test]
fn a_record_that_cannot_be_written_stops_the_run() {
    block_on(async {
        let events = two_shards().await;
        let mut view = Shard::new("parts");
        let record = query_checkpoint_id(&view).expect("a derivable id");
        let models = RecordingProjectionStore::failing_commits_under(record);

        let error = run_projection((&events).into(), &models, &mut view, &Json, chunk(8))
            .await
            .expect_err("the record's commit is refused");

        assert!(
            matches!(error, ProjectionError::RecordQuery(_)),
            "{error:?}"
        );
        assert_eq!(view.applied, 0);
        let pin = source_checkpoint_id(&view).expect("a derivable id");
        assert_eq!(
            models.checkpoint(&pin).await.expect("readable"),
            Checkpoint::NeverRun
        );
    });
}
