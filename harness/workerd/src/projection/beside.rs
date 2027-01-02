//! A projection applied beside an append, and events read beside it, on the real
//! `transactionSync` (#803, #804).
//!
//! `Object::save` is what an application would write: `append_sync` and
//! `happenstance::project_appended` in one transaction. `save_and_project`
//! judges it, and `/read-cost/save` meters it.

use core::fmt;
use core::num::NonZeroUsize;

use happenstance::bytes::Bytes;
use happenstance::{
    Appended, Chunk, Codec, CodecError, Delivered, DomainEvent, Json, Projection, Source,
    checkpoint_id, project_appended, run_projection,
};
use happenstance_cloudflare::projection_store::{
    CloudflareBatch, CloudflareProjectionStore, CloudflareProjectionStoreError,
};
use happenstance_cloudflare::{CloudflareEventStore, SqlStorage, SqlValue};
use happenstance_core::{
    Checkpoint, Event, EventStore, EventType, ProjectionId, Query, ReadOptions, SequencePosition,
    Tags,
};
use worker::{Error, Result, State, Storage};

use crate::append_in_transaction::Verdict;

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

    fn encode<C: Codec>(&self, codec: &C) -> core::result::Result<Bytes, CodecError> {
        codec.encode(&self.0)
    }

    fn decode<C: Codec>(
        codec: &C,
        _: &EventType,
        data: &Bytes,
    ) -> core::result::Result<Self, CodecError> {
        codec.decode(data).map(Self)
    }
}

/// Account `a`'s balance.
struct Balance {
    id: ProjectionId,
    scope: Tags,
}

impl Balance {
    fn new() -> Self {
        Self {
            id: ProjectionId::from_static("balances"),
            scope: Tags::empty(),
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
    ) -> core::result::Result<(), CloudflareProjectionStoreError> {
        batch.push(
            "INSERT INTO balance (account, amount) VALUES ('a', ?1) \
             ON CONFLICT (account) DO UPDATE SET amount = amount + excluded.amount",
            [SqlValue::Integer(event.into_event().0)],
        );
        Ok(())
    }
}

/// Both stores over the object's unprefixed tables, and its storage.
struct Object {
    sql: SqlStorage,
    log: CloudflareEventStore,
    models: CloudflareProjectionStore,
    storage: Storage,
}

/// What the object holds: events, the balance, and the view's checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    head: Option<SequencePosition>,
    balance: Option<i64>,
    checkpoint: Checkpoint,
}

impl Object {
    fn open(state: &State) -> Result<Self> {
        let sql = SqlStorage::from_state(state);
        let log = CloudflareEventStore::new(sql.clone());
        log.migrate().map_err(failed)?;
        let models =
            CloudflareProjectionStore::from_object_state(state.as_raw()).map_err(failed)?;
        models.migrate().map_err(failed)?;
        sql.exec(
            "CREATE TABLE IF NOT EXISTS balance (account TEXT PRIMARY KEY, amount INTEGER NOT NULL)",
            &[],
        )
        .map_err(failed)?;
        Ok(Self {
            sql,
            log,
            models,
            storage: state.storage(),
        })
    }

    fn source(&self) -> Result<Source<'_, CloudflareEventStore>> {
        let id = self.log.store_id().map_err(failed)?;
        Ok(Source::new(&self.log, id))
    }

    /// One deposit and its row, in the transaction this is called from.
    fn save(&self, amount: i64) -> Result<Appended> {
        let data = Deposited(amount).encode(&Json).map_err(failed)?;
        let events = [Event::new(DEPOSITED, data).map_err(failed)?];
        self.log.append_sync(&events, None).map_err(failed)?;
        let mut view = Balance::new();
        project_appended(self.source()?, &self.models, &mut view, &Json, &events).map_err(failed)
    }

    async fn held(&self) -> Result<Held> {
        let mut rows = self
            .sql
            .exec("SELECT amount FROM balance WHERE account = 'a'", &[])
            .map_err(failed)?;
        let balance = match rows.next_row().transpose().map_err(failed)? {
            None => None,
            Some(row) => match row.values() {
                [SqlValue::Integer(amount)] => Some(*amount),
                other => return Err(failed(format!("not a balance: {other:?}"))),
            },
        };
        let id = checkpoint_id(&Balance::new()).map_err(failed)?;
        Ok(Held {
            head: self.log.head().await.map_err(failed)?,
            balance,
            checkpoint: self.models.checkpoint_sync(&id).map_err(failed)?,
        })
    }
}

/// A save and its view commit together, are undone together, and after a failure
/// the caller swallowed the view is behind until a run puts it right.
///
/// Rejects a runtime, or a helper, whose rows outlive the transaction they were
/// written in, and a helper that moves the checkpoint past an event it missed.
///
/// # Errors
///
/// When the harness itself fails. What the case is about is a [`Verdict`].
pub(super) async fn save_and_project(state: &State) -> Result<Verdict> {
    let object = Object::open(state)?;

    let saved = object.storage.transaction_sync(|| object.save(7))?;
    let first = object.held().await?;
    let Some(head) = first.head else {
        return Ok(Verdict::Violated("the event did not land".to_owned()));
    };
    let expected = Held {
        head: Some(head),
        balance: Some(7),
        checkpoint: Checkpoint::Live { through: head },
    };
    if !matches!(saved, Appended::Projected(_)) || first != expected {
        return Ok(Verdict::Violated(format!(
            "a save answered {saved:?} and holds {first:?}, not {expected:?}"
        )));
    }

    let undone = object.storage.transaction_sync(|| -> Result<()> {
        object.save(100).map(drop)?;
        Err(failed("the application changed its mind"))
    });
    let after = object.held().await?;
    if undone.is_ok() || after != first {
        return Ok(Verdict::Violated(format!(
            "after a rollback the object holds {after:?}, not {first:?}"
        )));
    }

    object
        .sql
        .exec(
            "CREATE TRIGGER refuse_checkpoint BEFORE UPDATE ON projection_checkpoint \
             BEGIN SELECT RAISE(ABORT, 'armed'); END",
            &[],
        )
        .map_err(failed)?;
    let swallowed = object
        .storage
        .transaction_sync(|| Ok(object.save(11).ok()))?;
    object
        .sql
        .exec("DROP TRIGGER refuse_checkpoint", &[])
        .map_err(failed)?;
    let next = object.storage.transaction_sync(|| object.save(13))?;
    let behind = object.held().await?;
    if swallowed.is_some()
        || next != Appended::Behind
        || (behind.balance, behind.checkpoint) != (first.balance, first.checkpoint)
    {
        return Ok(Verdict::Violated(format!(
            "after a swallowed failure the next save answered {next:?} and holds {behind:?}"
        )));
    }

    let chunk = Chunk::of(NonZeroUsize::MIN);
    let mut view = Balance::new();
    let run = run_projection(object.source()?, &object.models, &mut view, &Json, chunk)
        .await
        .map_err(failed)?;
    let caught_up = object.held().await?;
    if run.applied != 2 || caught_up.balance != Some(31) {
        return Ok(Verdict::Violated(format!(
            "after {run:?} the object holds {caught_up:?}, not a balance of 31"
        )));
    }
    Ok(Verdict::Holds)
}

/// `read_sync` inside a real transaction sees what the transaction appended, and
/// not what it appends while the read is under way.
///
/// The log is longer than one page, so the read issues a statement after the
/// first of those appends has landed.
///
/// # Errors
///
/// [`save_and_project`]'s.
pub(super) fn read_in_transaction(state: &State) -> Result<Verdict> {
    const EVENTS: usize = 600;
    let object = Object::open(state)?;
    let opened = || Event::new("Opened", "{}").map_err(failed);

    let found = object.storage.transaction_sync(|| -> Result<usize> {
        let events = core::iter::repeat_with(opened)
            .take(EVENTS)
            .collect::<Result<Vec<_>>>()?;
        object.log.append_sync(&events, None).map_err(failed)?;
        let mut found: usize = 0;
        for event in object.log.read_sync(&Query::all(), ReadOptions::new()) {
            event.map_err(failed)?;
            found = found.saturating_add(1);
            if found > EVENTS {
                break;
            }
            if found.is_multiple_of(100) {
                object.log.append_sync(&[opened()?], None).map_err(failed)?;
            }
        }
        Ok(found)
    })?;
    if found != EVENTS {
        return Ok(Verdict::Violated(format!(
            "the read yielded {found} events, not {EVENTS}"
        )));
    }
    let after = object
        .log
        .read_sync(&Query::all(), ReadOptions::new())
        .collect::<core::result::Result<Vec<_>, _>>()
        .map_err(failed)?
        .len();
    Ok(if after == EVENTS.saturating_add(6) {
        Verdict::Holds
    } else {
        Verdict::Violated(format!("a later read yielded {after} events"))
    })
}

/// One save for `/read-cost/save` to meter: the append alone, or the append and
/// its view.
///
/// # Errors
///
/// When a statement fails, or the view was not brought along.
pub fn metered_save(state: &State, with_view: bool) -> Result<()> {
    let object = Object::open(state)?;
    object.storage.transaction_sync(|| {
        if with_view {
            return match object.save(7)? {
                Appended::Projected(_) => Ok(()),
                other => Err(failed(format!("the view was not brought along: {other:?}"))),
            };
        }
        let data = Deposited(7).encode(&Json).map_err(failed)?;
        let event = Event::new(DEPOSITED, data).map_err(failed)?;
        object.log.append_sync(&[event], None).map_err(failed)?;
        Ok(())
    })
}

/// `error` as the one error type `transaction_sync` accepts.
fn failed(error: impl fmt::Display) -> Error {
    Error::RustError(error.to_string())
}
