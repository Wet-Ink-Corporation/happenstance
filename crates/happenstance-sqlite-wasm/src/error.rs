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

    /// The store was called from inside one of its own SQLite calls, for
    /// example from a trace or an update hook on the connection.
    #[error("the store was called from inside one of its own SQLite calls")]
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

    /// The store was called from inside one of its own SQLite calls, for
    /// example from a trace or an update hook on the connection.
    #[error("the store was called from inside one of its own SQLite calls")]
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

    /// The batch given to `rollback` was begun on another store.
    #[error("the batch was begun on a different store")]
    ForeignBatch,
}
