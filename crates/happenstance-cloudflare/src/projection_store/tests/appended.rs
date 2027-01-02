//! `happenstance::project_appended` inside a transaction of the caller's own, over
//! both of this crate's stores (#804). `harness/workerd` runs it on the real
//! primitive.

use core::future::poll_fn;
use core::num::NonZeroUsize;
use core::pin::pin;
use core::task::{Context, Poll, Waker};

use happenstance::bytes::Bytes;
use happenstance::{
    Appended, Chunk, Codec, CodecError, Delivered, DomainEvent, Json, Projection, Source,
    checkpoint_id, project_appended, run_projection,
};
use happenstance_core::{Event, EventStore, EventType, Tags};
use wasm_bindgen_test::wasm_bindgen_test;
use worker::{Error, State, Storage};

use super::{
    Checkpoint, CloudflareBatch, CloudflareProjectionStore, CloudflareProjectionStoreError,
    ProjectionId, SqlStorage, balance, credit, open,
};
use crate::event_store::CloudflareEventStore;
use crate::host::arm_throw;

const DEPOSITED: EventType = EventType::from_static("Deposited");

/// An amount paid into account `a`.
struct Deposited(i64);

impl DomainEvent for Deposited {
    const EVENT_TYPES: &'static [EventType] = &[DEPOSITED];

    fn event_type(&self) -> EventType {
        DEPOSITED
    }

    fn tags(&self) -> Tags {
        Tags::empty()
    }

    fn encode<C: Codec>(&self, codec: &C) -> Result<Bytes, CodecError> {
        codec.encode(&self.0)
    }

    fn decode<C: Codec>(codec: &C, _: &EventType, data: &Bytes) -> Result<Self, CodecError> {
        codec.decode(data).map(Self)
    }
}

/// Account `a`'s balance: a running total, so an event applied twice shows.
struct Balance {
    id: ProjectionId,
    scope: Tags,
    /// Whether `apply` lets other work in before it writes.
    yields: bool,
}

impl Balance {
    fn new() -> Self {
        Self {
            id: ProjectionId::from_static("balances"),
            scope: Tags::empty(),
            yields: false,
        }
    }

    fn yielding() -> Self {
        Self {
            yields: true,
            ..Self::new()
        }
    }
}

impl Projection for Balance {
    type Event = Deposited;
    type Store = CloudflareProjectionStore;
    type Error = CloudflareProjectionStoreError;

    fn id(&self) -> &ProjectionId {
        &self.id
    }

    fn scope(&self) -> &Tags {
        &self.scope
    }

    async fn apply(
        &mut self,
        event: Delivered<Deposited>,
        batch: &mut CloudflareBatch,
    ) -> Result<(), CloudflareProjectionStoreError> {
        let mut waiting = self.yields;
        poll_fn(|_| {
            if core::mem::take(&mut waiting) {
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        })
        .await;
        credit(batch, event.into_event().0);
        Ok(())
    }
}

/// Both stores over one object, and the storage an application transacts on.
struct Object {
    sql: SqlStorage,
    log: CloudflareEventStore,
    models: CloudflareProjectionStore,
    storage: Storage,
}

fn deposited(amount: i64) -> Event {
    let data = Deposited(amount).encode(&Json).expect("it encodes");
    Event::new(DEPOSITED, data).expect("a valid event")
}

fn renamed() -> Event {
    Event::new("AccountRenamed", "{}").expect("a valid event")
}

/// An error as the one type `worker`'s transaction carries.
fn refused(error: impl core::fmt::Display) -> Error {
    Error::RustError(error.to_string())
}

impl Object {
    fn open() -> Self {
        let (host, sql, models) = open();
        let log = CloudflareEventStore::new(sql.clone());
        log.migrate().expect("the log's schema applies");
        Self {
            sql,
            log,
            models,
            storage: State::from(host.object_state()).storage(),
        }
    }

    fn source(&self) -> Source<'_, CloudflareEventStore> {
        Source::new(&self.log, self.log.store_id().expect("the identity reads"))
    }

    /// An append and its view, in the transaction this is called from.
    fn save(&self, view: &mut Balance, events: &[Event]) -> Result<Appended, Error> {
        self.log.append_sync(events, None).map_err(refused)?;
        project_appended(self.source(), &self.models, view, &Json, events).map_err(refused)
    }

    /// The whole of a run, in the one poll a transaction could give it. It is the
    /// helper `project_appended` is not: one that catches up.
    fn catch_up(&self) -> usize {
        let mut view = Balance::new();
        let run = pin!(run(self, &mut view));
        match run.poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(applied) => applied,
            Poll::Pending => panic!("this view never waits"),
        }
    }

    fn checkpoint(&self) -> Checkpoint {
        let id = checkpoint_id(&Balance::new()).expect("a valid id");
        self.models.checkpoint_sync(&id).expect("it reads")
    }
}

/// The runner, to the end of the log. How many events it applied.
async fn run(object: &Object, view: &mut Balance) -> usize {
    let chunk = Chunk::of(NonZeroUsize::MIN);
    run_projection(object.source(), &object.models, view, &Json, chunk)
        .await
        .expect("the run finishes")
        .applied
}

/// The event, its row and the checkpoint commit together, and a run after it has
/// nothing to do.
#[wasm_bindgen_test]
async fn a_save_and_its_view_commit_together() {
    let object = Object::open();

    let outcome = object
        .storage
        .transaction_sync(|| object.save(&mut Balance::new(), &[deposited(7), renamed()]))
        .expect("the transaction commits");

    assert!(matches!(outcome, Appended::Projected(done) if done.applied == 1));
    assert_eq!(balance(&object.sql), Some(7));
    assert_eq!(run(&object, &mut Balance::new()).await, 0);
    assert_eq!(balance(&object.sql), Some(7));
}

/// A later error in the caller's transaction takes back the event, its row and
/// the checkpoint, and the next save projects as if none of it had happened.
///
/// Rejects a helper that keeps anything about its progress outside the object's
/// storage.
#[wasm_bindgen_test]
async fn a_later_error_takes_the_event_and_its_view_back() {
    let object = Object::open();

    object
        .storage
        .transaction_sync(|| -> Result<(), Error> {
            object
                .save(&mut Balance::new(), &[deposited(7)])
                .map(drop)?;
            assert_eq!(balance(&object.sql), Some(7), "the control");
            Err(refused("the application changed its mind"))
        })
        .expect_err("the callback's error comes back");

    assert_eq!(object.log.head().await.expect("head reads"), None);
    assert_eq!(balance(&object.sql), None);
    assert_eq!(object.checkpoint(), Checkpoint::NeverRun);

    let next = object
        .storage
        .transaction_sync(|| object.save(&mut Balance::new(), &[deposited(5)]))
        .expect("the transaction commits");
    assert!(matches!(next, Appended::Projected(_)));
    assert_eq!(balance(&object.sql), Some(5));
}

/// An `apply` that waits fails the save, and takes the event back with it.
#[wasm_bindgen_test]
async fn an_apply_that_waits_takes_the_event_back() {
    let object = Object::open();

    let error = object
        .storage
        .transaction_sync(|| object.save(&mut Balance::yielding(), &[deposited(7)]))
        .expect_err("the view waited");

    assert!(error.to_string().contains("waited"), "{error}");
    assert_eq!(object.log.head().await.expect("head reads"), None);
    assert_eq!(balance(&object.sql), None);
}

/// A view that could not be written, with the error swallowed, is behind and not
/// wrong: the next save leaves it alone, and a run puts it right.
#[wasm_bindgen_test]
async fn a_swallowed_failure_leaves_the_view_behind() {
    let object = Object::open();
    let save = |amount| {
        object
            .storage
            .transaction_sync(|| Ok(object.save(&mut Balance::new(), &[deposited(amount)]).ok()))
    };
    let first = save(7).expect("it commits");
    assert!(matches!(first, Some(Appended::Projected(_))));
    // Fires after the batch has credited the balance.
    arm_throw(
        &object.sql,
        "INSERT INTO projection_checkpoint",
        "disk I/O error",
    );

    assert_eq!(save(11).expect("the caller chose to commit"), None);
    assert_eq!(balance(&object.sql), Some(7));

    let third = save(13).expect("it commits");
    assert_eq!(third, Some(Appended::Behind));
    assert_eq!(run(&object, &mut Balance::new()).await, 2);
    assert_eq!(balance(&object.sql), Some(31));
}

/// A save made while a run of the same view waits in its `apply` counts nothing
/// twice, whether or not the view wants the new event.
///
/// The control is the helper this one is not. Catching up commits the event the
/// waiting run has in hand, at the position that run will commit at too, and a
/// commit at an equal position is accepted (PS-22).
#[wasm_bindgen_test]
async fn a_save_during_a_waiting_run_counts_nothing_twice() {
    for (event, left, total) in [
        (renamed(), Appended::Unaffected, 7),
        (deposited(11), Appended::Behind, 7),
    ] {
        let object = Object::open();
        object
            .log
            .append_sync(&[deposited(7)], None)
            .expect("it lands");
        let mut view = Balance::yielding();
        let mut running = pin!(run(&object, &mut view));
        let mut context = Context::from_waker(Waker::noop());
        assert!(running.as_mut().poll(&mut context).is_pending());

        let outcome = object
            .storage
            .transaction_sync(|| object.save(&mut Balance::new(), &[event]))
            .expect("the save commits");

        assert_eq!(outcome, left);
        assert_eq!(running.await, 1);
        assert_eq!(balance(&object.sql), Some(total));
    }

    let object = Object::open();
    object
        .log
        .append_sync(&[deposited(7)], None)
        .expect("it lands");
    let mut view = Balance::yielding();
    let mut running = pin!(run(&object, &mut view));
    let mut context = Context::from_waker(Waker::noop());
    assert!(running.as_mut().poll(&mut context).is_pending());
    assert_eq!(object.catch_up(), 1);
    assert_eq!(running.await, 1);
    assert_eq!(
        balance(&object.sql),
        Some(14),
        "the control counts it twice"
    );
}
