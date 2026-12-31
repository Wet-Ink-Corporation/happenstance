//! An append and its projection in one transaction of the caller's own, over the
//! shim's model. `harness/workerd` runs the same sequence on the real primitive,
//! where the nesting is `workerd`'s and not a savepoint of ours.

use happenstance_core::{
    AppendCondition, Event, EventStore, EventType, Query, QueryItem, SequencePosition,
};
use wasm_bindgen_test::wasm_bindgen_test;
use worker::{Error, State, Storage};

use super::{
    Authority, Checkpoint, CloudflareProjectionStore, SqlStorage, balance, credit, id, open,
};
use crate::event_store::CloudflareEventStore;
use crate::host::arm_throw;

/// The one event type the projection here wants.
const DEPOSITED: EventType = EventType::from_static("Deposited");

/// Both stores over one object, and the storage an application transacts on.
struct Object {
    sql: SqlStorage,
    log: CloudflareEventStore,
    models: CloudflareProjectionStore,
    storage: Storage,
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
        let storage = State::from(host.object_state()).storage();
        Self {
            sql,
            log,
            models,
            storage,
        }
    }

    fn checkpoint(&self) -> Checkpoint {
        self.models.checkpoint_sync(&id()).expect("it reads")
    }

    /// Appends one event outside any transaction of the caller's.
    fn append(&self, event_type: &str) -> SequencePosition {
        let event = Event::new(event_type, "{}").expect("a valid event");
        self.log.append_sync(&[event], None).expect("it lands")
    }

    /// Appends one deposit and projects it, in the transaction this is called
    /// from.
    fn deposit(&self, amount: i64) -> Result<(), Error> {
        let event = Event::new(DEPOSITED, "{}").map_err(refused)?;
        let position = self.log.append_sync(&[event], None).map_err(refused)?;
        let mut batch = self.models.batch();
        credit(&mut batch, amount);
        self.models
            .commit_sync(batch, &id(), position, Authority::Live)
            .map_err(refused)
    }

    /// Whether the projection has seen every deposit, as `commit_sync`'s
    /// documentation says to ask.
    fn is_caught_up(&self) -> bool {
        let through = match self.checkpoint() {
            Checkpoint::NeverRun => None,
            Checkpoint::Live { through } => Some(through),
            other => panic!("nothing here rebuilds: {other:?}"),
        };
        let wanted = Query::from_item(QueryItem::of_types([DEPOSITED]).expect("one type"));
        let missed = AppendCondition::new(wanted).after_every_guard_opt(through);
        !self.log.is_violated_sync(&missed).expect("the probe reads")
    }
}

/// The event, the row and the checkpoint commit together, at one position.
#[wasm_bindgen_test]
async fn the_event_its_row_and_the_checkpoint_commit_together() {
    let object = Object::open();

    object
        .storage
        .transaction_sync(|| object.deposit(7))
        .expect("the transaction commits");

    let head = object.log.head().await.expect("head reads");
    assert_eq!(balance(&object.sql), Some(7));
    assert_eq!(
        object.checkpoint(),
        Checkpoint::Live {
            through: head.expect("one event")
        }
    );
}

/// An error after both removes all three, and both stores still work.
///
/// Rejects a `commit_sync` whose nested transaction is durable before the outer
/// one: the checkpoint would point past the end of the log.
#[wasm_bindgen_test]
async fn an_error_after_both_removes_all_three() {
    let object = Object::open();

    object
        .storage
        .transaction_sync(|| -> Result<(), Error> {
            object.deposit(7)?;
            Err(refused("the application changed its mind"))
        })
        .expect_err("the callback's error comes back");

    assert_eq!(object.log.head().await.expect("head reads"), None);
    assert_eq!(balance(&object.sql), None);
    assert_eq!(object.checkpoint(), Checkpoint::NeverRun);
    object
        .storage
        .transaction_sync(|| object.deposit(5))
        .expect("the next transaction commits");
    assert_eq!(balance(&object.sql), Some(5));
}

/// A failed `commit_sync` whose error the caller swallows undoes the rows it had
/// written and nothing else: the event stays, and the projection is behind rather
/// than wrong.
///
/// Rejects a `commit_sync` that leaves the undoing to the caller's transaction,
/// which commits here.
#[wasm_bindgen_test]
async fn a_swallowed_commit_failure_leaves_the_projection_behind_the_log() {
    let object = Object::open();
    object
        .storage
        .transaction_sync(|| object.deposit(7))
        .expect("the control commits");
    let before = object.checkpoint();
    let head = object.log.head().await.expect("head reads");
    // Fires after the batch has credited the balance.
    arm_throw(
        &object.sql,
        "INSERT INTO projection_checkpoint",
        "disk I/O error",
    );

    object
        .storage
        .transaction_sync(|| {
            object
                .deposit(100)
                .expect_err("the checkpoint write throws");
            Ok(())
        })
        .expect("the caller chose to commit");

    assert!(object.log.head().await.expect("head reads") > head);
    assert_eq!(balance(&object.sql), Some(7));
    assert_eq!(object.checkpoint(), before);
    assert!(
        !object.is_caught_up(),
        "the next write must not project over it"
    );
}

/// An event the projection does not want, landing after its checkpoint, does not
/// make it behind. One it does want does.
///
/// Rejects the check that compares the checkpoint with the head of the log. It
/// calls the projection behind after the first unrelated event, and the runner,
/// which finds nothing to apply, never moves the checkpoint to clear it.
#[wasm_bindgen_test]
async fn only_an_event_the_projection_wants_puts_it_behind() {
    let object = Object::open();
    assert!(object.is_caught_up(), "an empty log");
    object.append("AccountRenamed");
    assert!(object.is_caught_up(), "never run, and nothing to run on");

    object
        .storage
        .transaction_sync(|| object.deposit(7))
        .expect("the transaction commits");
    let unrelated = object.append("AccountRenamed");
    assert_eq!(
        object.log.head().await.expect("head reads"),
        Some(unrelated)
    );
    assert_ne!(object.checkpoint(), Checkpoint::Live { through: unrelated });
    assert!(object.is_caught_up(), "an unrelated event at the tail");

    object.append("Deposited");
    assert!(!object.is_caught_up(), "a deposit nobody projected");
}

/// The probe sees what the same transaction appended, and appends nothing.
#[wasm_bindgen_test]
async fn the_probe_sees_the_transaction_it_is_in() {
    let object = Object::open();
    let mut seen = None;

    object
        .storage
        .transaction_sync(|| -> Result<(), Error> {
            object.append("Deposited");
            seen = Some(object.is_caught_up());
            Err(refused("undone"))
        })
        .expect_err("the callback's error comes back");

    assert_eq!(seen, Some(false));
    assert!(object.is_caught_up(), "the event went with the transaction");
    assert_eq!(object.log.head().await.expect("head reads"), None);
}
