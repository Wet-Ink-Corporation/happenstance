//! The files, the edges between them, and the steps the program takes.

use core::cell::Cell;
use core::convert::Infallible;
use std::path::Path;

use happenstance::{
    EventStore, Query, ReadOptions, SequencePosition, SequencedEvent, StoreId, collect,
};
use happenstance_sqlite::event_store::{SqliteEventStore, SqliteEventStoreError};
use happenstance_sync::runner::{Adjudicate, Edge, EdgeState, StepError, StepFailure};
use happenstance_sync::wire::{ResumeToken, Route};
use happenstance_sync::{
    Classify, Exchange, FailureClass, IngestStore, RemoteSyncPeer, ServeError, StoreResume,
    StoreSyncPeer, SyncPeer, WriteGroupStore, serve_sync,
};

use super::budget::{Area, BudgetError, WithinBudget, area_tag, is_spending};
use super::error::PartError;
use super::push_check::{Checked, CheckedError};
use super::slice::Slice;

/// How many steps in a row may move nothing before a sync is reported as
/// stuck. Nothing here waits for a network, so this bounds a loop and not a
/// delay.
const MAX_IDLE_STEPS: usize = 16;

/// One slice store, and the hub's own edge that keeps it level with the hub.
///
/// The edge runs on the hub's side. It reads the hub through a [`Slice`], and
/// the slice store answers as its peer. Nobody signs in to this edge, so it
/// reaches the slice store unchecked.
#[derive(Debug)]
pub struct SliceStore {
    store: SqliteEventStore,
    hub: StoreId,
    area: Area,
    view: Slice<SqliteEventStore>,
    peer: StoreSyncPeer<SqliteEventStore, SqliteEventStore>,
    feed: Edge<StoreResume, WithinBudget>,
}

impl SliceStore {
    /// Opens `file` as the slice store for `area` of `hub`, holding only what
    /// the hub wrote after `since`.
    ///
    /// # Errors
    ///
    /// [`PartError::Store`] if the file does not open.
    pub fn open(
        file: &Path,
        hub: &SqliteEventStore,
        area: Area,
        since: Option<SequencePosition>,
    ) -> Result<Self, PartError> {
        Self::answering(file, hub, area, since, area)
    }

    /// The same, with the hub's reversals tagged for `answer` and not for
    /// `area`. It exists to show what goes wrong when the two differ.
    ///
    /// # Errors
    ///
    /// As [`open`](Self::open).
    pub fn answering(
        file: &Path,
        hub: &SqliteEventStore,
        area: Area,
        since: Option<SequencePosition>,
        answer: Area,
    ) -> Result<Self, PartError> {
        let store = SqliteEventStore::open(file)?;
        // Every clone below is a second handle onto one file, not a copy of
        // the log: the peer, the view and the rule each keep their own.
        let view = Slice::new(hub.clone(), area_tag(area).map_err(BudgetError::Tag)?);
        Ok(Self {
            view: match since {
                Some(position) => view.since(position),
                None => view,
            },
            peer: StoreSyncPeer::new(store.clone(), store.clone()),
            feed: Edge::new().with_adjudicator(WithinBudget::new(hub.clone(), answer)),
            store,
            hub: hub.store_id(),
            area,
        })
    }

    /// The slice store itself: what a device syncs with.
    #[must_use]
    pub const fn store(&self) -> &SqliteEventStore {
        &self.store
    }

    /// Brings the slice store and the hub level with each other.
    ///
    /// # Errors
    ///
    /// [`PartError::Feed`] with the step that failed, or
    /// [`PartError::NeverSettled`].
    pub async fn feed(&mut self) -> Result<(), PartError> {
        let settled = settle(&mut self.feed, &self.peer, &self.view)
            .await
            .map_err(|error| PartError::Feed(Box::new(error)))?;
        settled.then_some(()).ok_or(PartError::NeverSettled)
    }
}

/// The way in to one slice store, for one signed-in device.
///
/// A real one is an HTTP handler. It works out who is asking, picks the slice
/// store that person may use, and calls `serve_sync`. This one is a function
/// call, and a flag stands for whether the person still has access.
#[derive(Debug)]
pub struct Door {
    far: StoreSyncPeer<SqliteEventStore, Checked<SqliteEventStore>>,
    open: Cell<bool>,
}

impl Exchange for Door {
    type Error = DoorError;

    async fn exchange(&self, route: Route, request: Vec<u8>) -> Result<Vec<u8>, DoorError> {
        if !self.open.get() {
            return Err(DoorError::NoAccess);
        }
        Ok(serve_sync(&self.far, route, &request).await?)
    }
}

/// Why the door gave no answer.
#[derive(Debug, thiserror::Error)]
pub enum DoorError {
    /// This person may not use this slice store any more.
    #[error("no access to this part of the account")]
    NoAccess,
    /// The slice store's side failed, or refused a push.
    #[error(transparent)]
    Serve(
        #[from] ServeError<SqliteEventStoreError, CheckedError<SqliteEventStoreError>, Infallible>,
    ),
}

impl Classify for DoorError {
    /// Lost access is `Stop`: the edge halts both ways and says so.
    fn class(&self) -> FailureClass {
        match self {
            Self::NoAccess => FailureClass::Stop,
            Self::Serve(error) => error.class(),
        }
    }
}

/// A device: its own file, and one edge to one slice store.
///
/// Its edge and its store know nothing of slices. To them the far side is an
/// ordinary central store, synced whole.
#[derive(Debug)]
pub struct Till {
    store: SqliteEventStore,
    peer: RemoteSyncPeer<Door>,
    edge: Edge<ResumeToken>,
}

impl Till {
    /// Opens `file` as a device that syncs with `slice`, where its pushes are
    /// checked before they land.
    ///
    /// # Errors
    ///
    /// [`PartError::Store`] if the file does not open.
    pub fn open(file: &Path, slice: &SliceStore) -> Result<Self, PartError> {
        let tag = area_tag(slice.area).map_err(BudgetError::Tag)?;
        let checked = Checked::new(slice.store.clone(), tag, slice.hub, is_spending);
        let far = StoreSyncPeer::new(slice.store.clone(), checked);
        let limits = far.limits();
        let door = Door {
            far,
            open: Cell::new(true),
        };
        Ok(Self {
            store: SqliteEventStore::open(file)?,
            peer: RemoteSyncPeer::new(door, limits),
            edge: Edge::new(),
        })
    }

    /// The device's own log.
    #[must_use]
    pub const fn store(&self) -> &SqliteEventStore {
        &self.store
    }

    /// Syncs with the slice store until both hold the same, or the edge has
    /// parked its push and has nothing left to pull.
    ///
    /// # Errors
    ///
    /// [`PartError::Sync`] with the step that failed, or
    /// [`PartError::NeverSettled`].
    pub async fn sync(&mut self) -> Result<(), PartError> {
        let settled = settle(&mut self.edge, &self.peer, &self.store)
            .await
            .map_err(|error| PartError::Sync(Box::new(error)))?;
        settled.then_some(()).ok_or(PartError::NeverSettled)
    }

    /// Ends this device's access.
    pub fn close_the_door(&self) {
        self.peer.exchange().open.set(false);
    }

    /// Whether the edge still exchanges, and if not, why.
    #[must_use]
    pub const fn state(&self) -> EdgeState {
        self.edge.status().state
    }
}

/// Steps `edge` until nothing is left to move in either direction, or its push
/// is parked and nothing is left to pull. `false` if it never got there.
///
/// A step that parks the push reports the refusal as an error, once. The edge
/// goes on pulling after it, so this does too, and the caller reads the state.
/// Every other failure is returned.
async fn settle<P, S, A>(
    edge: &mut Edge<P::Resume, A>,
    peer: &P,
    store: &S,
) -> Result<bool, StepFailure<P, S, A>>
where
    P: SyncPeer,
    S: WriteGroupStore + IngestStore,
    A: Adjudicate,
{
    let mut idle = 0_usize;
    while idle < MAX_IDLE_STEPS {
        idle = idle.saturating_add(1);
        match edge.step(peer, store).await {
            Ok(stepped) => {
                let pulled = stepped
                    .ingested
                    .appended
                    .saturating_add(stepped.ingested.skipped);
                let parked = matches!(edge.status().state, EdgeState::PushParked(_));
                if edge.status().is_synced() || (parked && pulled == 0) {
                    return Ok(true);
                }
                if pulled > 0 || stepped.pushed > 0 {
                    idle = 0;
                }
            }
            Err(error) => {
                // The refusal that parked the push, or a push about to be tried
                // again with half the writes, to find the one that is refused.
                // Only a push: a pull that fails beside a parked push, on a full
                // disk say, is a failure of its own.
                let goes_on = match edge.status().state {
                    EdgeState::PushParked(_) => true,
                    EdgeState::Running => {
                        matches!(error.class(), FailureClass::Split | FailureClass::Park)
                    }
                    _ => false,
                };
                if !(goes_on && matches!(error, StepError::Push(_))) {
                    return Err(error);
                }
            }
        }
    }
    Ok(false)
}

/// Every event in `store`, in its own order.
///
/// # Errors
///
/// The store's own, if it cannot be read.
pub async fn log(store: &SqliteEventStore) -> Result<Vec<SequencedEvent>, SqliteEventStoreError> {
    collect(EventStore::read(store, &Query::all(), ReadOptions::new())).await
}
