//! What can go wrong in the stores themselves.

use happenstance_core::{InvalidEventType, InvalidTag, SequencePosition};

/// How [`BrowserEventStore`](crate::BrowserEventStore) fails for its own
/// reasons. A violated append condition is not one of them: that is
/// [`AppendError::ConditionViolated`](happenstance_core::AppendError::ConditionViolated).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BrowserEventStoreError {
    /// SQLite, or the browser storage under it, refused.
    #[error("SQLite failed")]
    Sqlite(#[from] rusqlite::Error),

    /// Another call into SQLite had not returned. This one came from inside the
    /// work given to
    /// [`with_connection`](crate::BrowserProjectionStore::with_connection), or
    /// from a trace or an update hook on a store's connection. Nothing was read or
    /// written.
    ///
    /// A panic in a browser ends the call without giving the turn back. If one
    /// happened in a store, every store answers this until the worker is
    /// started again.
    #[error("the store was called while another call into SQLite was running")]
    Reentered,

    /// The file was written by a version this one does not read.
    #[error("the file is at schema version {found}, and this build reads version {supported}")]
    UnsupportedSchemaVersion {
        /// The version in the file.
        found: u32,
        /// The one this build reads.
        supported: u32,
    },

    /// The file has events and no store identity. A new one would give the
    /// events already in it a second identity, so the store does not open.
    #[error("the file holds a schema and no store identity")]
    MissingIdentity,

    /// A store identity is sixteen bytes, and this one is not.
    #[error("a stored store identity is {len} bytes, and one is sixteen")]
    MalformedIdentity {
        /// How many bytes were there.
        len: usize,
    },

    /// A position is a whole number above zero.
    #[error("stored position {0} is not a valid sequence position")]
    InvalidPosition(i64),

    /// An event that was stored without its identity.
    #[error("the event at position {position} carries no origin identity")]
    UnstampedEvent {
        /// Where it is.
        position: SequencePosition,
    },

    /// A stored event type no event could have been given.
    #[error("a stored event type is invalid")]
    StoredEventType(#[from] InvalidEventType),

    /// A stored tag no event could have been given.
    #[error("a stored tag is invalid")]
    StoredTag(#[from] InvalidTag),

    /// Tags are text, and these bytes are not.
    #[error("a stored tag column is not valid UTF-8")]
    CorruptTags,
    /// An event from another store has a position past the end of SQLite's
    /// integers, so it can never be stored here. Nothing in the call was.
    #[cfg(feature = "sync")]
    #[error("origin position {position} does not fit a SQLite integer")]
    OriginPositionOutOfRange {
        /// The position its own store gave it.
        position: SequencePosition,
    },
    /// The guard of the write group that starts here could not be written, or
    /// what is stored is not one this build reads.
    #[cfg(feature = "sync")]
    #[error("the guard of the write group at position {first} cannot be stored or read")]
    StoredGuard {
        /// The first position of the group.
        first: SequencePosition,
        /// What the codec said.
        source: happenstance_sync::write_group::GuardCodecError,
    },
    /// A row names a write group that the log had already moved past. This
    /// store never writes one, so the file was damaged or edited.
    #[cfg(feature = "sync")]
    #[error("the stored write groups are out of order")]
    GroupOrder(#[from] happenstance_sync::write_group::GroupOrderError),
}

/// How [`BrowserProjectionStore`](crate::BrowserProjectionStore) fails for its
/// own reasons. A checkpoint that would go backwards and a reset that is refused
/// are not among them: the port has its own errors for those.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BrowserProjectionStoreError {
    /// SQLite, or the browser storage under it, refused. A read model's own
    /// statement fails here too.
    #[error("SQLite failed")]
    Sqlite(#[from] rusqlite::Error),

    /// Another call into SQLite had not returned. This one came from inside the
    /// work given to
    /// [`with_connection`](crate::BrowserProjectionStore::with_connection), or
    /// from a trace or an update hook on a store's connection. Nothing was read or
    /// written.
    ///
    /// A panic in a browser ends the call without giving the turn back. If one
    /// happened in a store, every store answers this until the worker is
    /// started again.
    #[error("the store was called while another call into SQLite was running")]
    Reentered,

    /// The file was written by a version this one does not read.
    #[error(
        "the file is at projection schema version {found}, and this build reads \
         version {supported}"
    )]
    UnsupportedSchemaVersion {
        /// The version in the file.
        found: u32,
        /// The latest one this build reads.
        supported: u32,
    },

    /// A position is a whole number above zero.
    #[error("stored checkpoint position {0} is not a valid sequence position")]
    InvalidPosition(i64),

    /// A checkpoint says its read model is in a state this build has no name
    /// for. To call that finished would be a guess.
    #[error("stored checkpoint authority {0:?} is not one this build knows")]
    InvalidAuthority(String),

    /// The work given to
    /// [`with_connection`](crate::BrowserProjectionStore::with_connection) began a
    /// transaction and did not end it. What it wrote there has been undone.
    #[error("a transaction was left open on the store's connection, and was undone")]
    TransactionLeftOpen,

    /// A batch held a statement that cannot write. That is a mistake in a
    /// `SELECT`, and `COMMIT` or `ROLLBACK` would end the store's transaction
    /// before it had moved the checkpoint. A trigger statement with nothing to do
    /// is refused as well: see [`push`](crate::BrowserBatch::push). Nothing in the
    /// batch was written.
    #[error("a batch holds a statement that writes nothing: {0}")]
    NotAWrite(String),

    /// The batch given to `rollback` was begun on another store.
    #[error("the batch was begun on a different store")]
    ForeignBatch,
}
