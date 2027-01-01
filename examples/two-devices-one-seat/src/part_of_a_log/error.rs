//! What the program can fail with.

use happenstance::AppendError;
use happenstance_sqlite::event_store::{SqliteEventStore, SqliteEventStoreError};
use happenstance_sync::runner::StepFailure;
use happenstance_sync::{RemoteSyncPeer, StoreSyncPeer};

use super::budget::{BudgetError, WithinBudget};
use super::slice::Slice;
use super::world::Door;

/// How a step of the hub's own edge fails: its peer is a slice store, its local
/// store is the hub seen through a [`Slice`], and its rule is the hub's.
pub type FeedStep = StepFailure<
    StoreSyncPeer<SqliteEventStore, SqliteEventStore>,
    Slice<SqliteEventStore>,
    WithinBudget,
>;

/// How a step of a device's edge fails.
pub type TillStep = StepFailure<RemoteSyncPeer<Door>, SqliteEventStore>;

/// What the program can fail with.
///
/// The two step failures are boxed because they are large, and every `Result`
/// here would otherwise be as wide as they are.
#[derive(Debug, thiserror::Error)]
pub enum PartError {
    /// A store did not open, or its log could not be read.
    #[error("a store failed")]
    Store(#[from] SqliteEventStoreError),
    /// An append with no decision behind it failed.
    #[error("appending")]
    Append(#[from] AppendError<SqliteEventStoreError>),
    /// A decision said no, or could not be made.
    #[error(transparent)]
    Budget(#[from] BudgetError),
    /// The hub's edge could not bring a slice store level with the hub.
    #[error("the hub could not feed a slice store")]
    Feed(#[source] Box<FeedStep>),
    /// A device could not sync.
    #[error("a device could not sync")]
    Sync(#[source] Box<TillStep>),
    /// An edge kept stepping and moved nothing.
    #[error("an edge never settled")]
    NeverSettled,
    /// What happened could not be written, or a file's size not read.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
