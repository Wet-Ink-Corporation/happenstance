//! The failure modes a Postgres adapter actually has.
//!
//! Two enums rather than one, because the two ports have independent `Error`
//! associated types and merging them would force every event-store caller to
//! match on projection-store variants it can never see.
//!
//! Neither enum carries a `ConditionViolated` variant. An append-condition
//! violation is not an adapter failure — the contract reports it through
//! [`AppendError::ConditionViolated`](happenstance_core::AppendError), so that a
//! caller can tell "rebuild the decision model and retry" from "something broke"
//! without knowing which adapter it holds.

use happenstance_core::{InvalidEventType, InvalidTag};

/// How [`PostgresEventStore`](crate::event_store::PostgresEventStore) fails for
/// its own reasons.
///
/// The decoding variants are not defensive padding. A row is written by one
/// version of this adapter and read back by another, and the contract types
/// enforce invariants that the Postgres column types do not: `position` is
/// `bigint`, which is signed and admits `0` and negatives, while
/// [`SequencePosition`](happenstance_core::SequencePosition) is a `NonZeroU64`;
/// `event_type` and `tag` are `text`, which admits control characters and
/// over-long values that [`EventType`](happenstance_core::EventType) and
/// [`Tag`](happenstance_core::Tag) reject. Every one of those is a real row a
/// real database can hand back, and the alternative to a variant is a panic in a
/// library.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PostgresEventStoreError {
    /// The driver, the pool or the server rejected the work.
    ///
    /// This is the common case and it is deliberately not flattened into
    /// per-`SQLSTATE` variants: `sqlx::Error::Database` already exposes the code
    /// through
    /// [`DatabaseError::code`](sqlx::error::DatabaseError::code), and a variant
    /// per code would be a second, worse copy of that.
    #[error("postgres rejected the work")]
    Driver(#[from] sqlx::Error),

    /// A row carried a `position` outside the contract's domain.
    ///
    /// `bigint` is signed and admits zero; `SequencePosition` is a `NonZeroU64`.
    /// The gap between the two is exactly this variant.
    #[error("stored position {value} is not a valid sequence position")]
    PositionOutOfRange {
        /// The value as Postgres returned it.
        value: i64,
    },

    /// A row carried an `event_type` that no longer passes validation.
    #[error("stored event type is not valid: {0}")]
    EventType(#[source] InvalidEventType),

    /// A row carried a tag that no longer passes validation.
    #[error("stored tag is not valid: {0}")]
    Tag(#[source] InvalidTag),

    /// `store_meta` has no `store_id` row.
    ///
    /// Almost always means migration 1 has not been applied to the schema this
    /// pool resolves against. Spelled as its own variant rather than as a
    /// `Driver` error because "the schema is not there" and "the server refused
    /// the query" send a reader to entirely different places, and at 2am the
    /// difference is the whole diagnosis.
    #[error(
        "this store has no identity: `store_meta` has no `store_id` row, so migration 1 has probably not been applied to this schema"
    )]
    MissingIdentity,

    /// The `store_id` row is not sixteen bytes.
    ///
    /// [`StoreId`](happenstance_core::StoreId) is `[u8; 16]` exactly, and the
    /// schema's `CHECK` says so — so reaching this means something wrote the row
    /// without going through either.
    #[error("this store's identity is {len} bytes, and a `StoreId` is exactly 16")]
    MalformedIdentity {
        /// The length actually stored.
        len: usize,
    },

    /// A row carries no `EventId`.
    ///
    /// Every event this store appends is stamped with `origin_store` and
    /// `origin_position` in the same statement that inserts it, so a row missing
    /// either was written by something other than this adapter. Reported rather
    /// than papered over with a synthesised id, because a synthesised `EventId`
    /// is a replication identity this store has no authority to mint.
    #[error(
        "the event at position {position} carries no origin identity; it was not written by this adapter"
    )]
    UnstampedEvent {
        /// Where the unstamped row sits.
        position: happenstance_core::SequencePosition,
    },

    /// The task a read stream handed its work to did not finish.
    ///
    /// `read` spawns each page's statement onto the runtime rather than polling
    /// it inline, so that the read's state is fixed no later than the first poll
    /// (ES-11) rather than whenever the caller next gets round to polling. A
    /// spawned task can panic or be cancelled, and neither is something the
    /// caller can act on — but ending the stream silently would look exactly
    /// like an empty log, which is why this is an error rather than a `None`.
    #[error("the task this read handed its work to did not finish")]
    Worker(#[from] tokio::task::JoinError),

    /// `read` was polled outside a tokio runtime.
    ///
    /// The stream needs a runtime to hand its work to, and `read` is not `async`
    /// — deliberately, because nesting the stream inside a future drops `+ Send`
    /// from it — so nothing forces the caller to be on one. Reported rather than
    /// panicked: a library that panics on a legitimate call pattern has made the
    /// caller's mistake into its own crash.
    #[error(
        "this read stream was polled outside a tokio runtime, and it needs one to open its snapshot"
    )]
    NoRuntime,

    /// A row's `xact_id` could not be read as the mechanism's frontier type.
    ///
    /// Kept for code that matches on it, and returned by nothing: the store
    /// writes the column and never decodes it, and the frontier is worked out by
    /// the server.
    #[error(
        "a row's `xact_id` could not be read as an xid8; the schema is not the one this adapter wrote"
    )]
    UnreadableTransactionId,

    /// An ingested event's origin position is past the largest a `bigint`
    /// holds, so it cannot be stored. Refused before the transaction opens.
    ///
    /// Produced only by ingest, behind `sync`. The enum is
    /// `#[non_exhaustive]`, so a variant that appears under a feature breaks
    /// no exhaustive match.
    #[cfg(feature = "sync")]
    #[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
    #[error("origin position {position} is past the largest a `bigint` holds")]
    OriginPositionOutOfRange {
        /// The origin position as the peer sent it.
        position: happenstance_core::SequencePosition,
    },

    /// The guard of a write group could not be put into `group_guard` on its
    /// way in, or read back out of it (#420).
    ///
    /// On the way in the ingest's transaction is rolled back, so nothing in
    /// the call was written. On the way out the stored bytes are not a guard
    /// this build's codec reads, which only a damaged schema or a newer
    /// build's format holds; the group is not forwarded without it. Behind
    /// `sync`, for the reason [`OriginPositionOutOfRange`](Self::OriginPositionOutOfRange)
    /// is.
    #[cfg(feature = "sync")]
    #[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
    #[error("the guard of write group {first} could not be stored or read back")]
    StoredGuard {
        /// The write group the guard belongs to.
        first: happenstance_core::SequencePosition,
        /// Why the codec refused it.
        #[source]
        source: happenstance_sync::write_group::GuardCodecError,
    },

    /// The group read handed its page builder a row naming a write group it
    /// had already passed, so the log cannot be paged in whole groups.
    ///
    /// The read orders its rows by group, so no schema this adapter wrote
    /// produces one; a hand-edited `write_group` can. Behind `sync`, for the
    /// reason [`OriginPositionOutOfRange`](Self::OriginPositionOutOfRange) is.
    #[cfg(feature = "sync")]
    #[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
    #[error("the stored write groups are out of order")]
    GroupOrder(#[from] happenstance_sync::write_group::GroupOrderError),

    /// A newer build has migrated this schema.
    ///
    /// Refused rather than worked against, because what a later migration
    /// changed is what this build does not know. Raised on a handle's first
    /// use, by every append and every ingest, and by
    /// [`migration::apply`](crate::migration::apply), which changes nothing.
    /// Deploy the newer build.
    #[error(
        "this build understands event log schema version {supported}, and the database is at \
         version {found}; a newer build has migrated it"
    )]
    UnsupportedSchemaVersion {
        /// The version the database carries.
        found: u32,
        /// The version this build knows.
        supported: u32,
    },

    /// The schema is older than this build writes, or no migration has reached
    /// it.
    ///
    /// Run [`migration::apply`](crate::migration::apply) against it. The store
    /// never migrates on its own, because a migration is the deployment's to
    /// time. The handle that was refused works once it is done.
    #[error(
        "the event log's schema is at {}, and this build requires version {required}; run \
         `migration::apply` against it before deploying this build",
        found.map_or_else(|| "no recorded version".to_owned(), |found| format!("version {found}"))
    )]
    SchemaNeedsMigration {
        /// The version the database carries. `None` for a schema from before
        /// `0.9.0`, which recorded none, and for an empty one.
        found: Option<u32>,
        /// The version this build writes.
        required: u32,
    },

    /// The schema already holds something called `event` that is not this
    /// crate's log, so [`migration::apply`](crate::migration::apply) refused
    /// it and changed nothing.
    ///
    /// Give the log a schema of its own, first on the pool's `search_path`.
    #[error("schema `{schema}` already holds an unrelated relation called `event`")]
    ForeignEventTable {
        /// The schema the log would have been created in.
        schema: String,
    },
}

/// How [`PostgresProjectionStore`](crate::projection_store::PostgresProjectionStore)
/// fails.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PostgresProjectionStoreError {
    /// The driver, the pool or the server rejected the work.
    #[error("postgres rejected the work")]
    Driver(#[from] sqlx::Error),

    /// A stored checkpoint was outside the contract's domain.
    ///
    /// Same gap as
    /// [`PostgresEventStoreError::PositionOutOfRange`], for the same reason: a
    /// checkpoint is a `SequencePosition` stored in a signed `bigint`.
    #[error("stored checkpoint {value} is not a valid sequence position")]
    CheckpointOutOfRange {
        /// The value as Postgres returned it.
        value: i64,
    },

    /// A stored checkpoint recorded an authority that is not one of the two
    /// [`Authority`](happenstance_core::Authority) variants.
    ///
    /// Migration 2 carries a `CHECK` that makes this unreachable through this
    /// adapter, so reaching it means the table was written by something else —
    /// which is precisely when a caller wants to be told rather than handed a
    /// plausible default. Defaulting to `Live` would report a half-finished
    /// rebuild as a live projection.
    #[error("stored checkpoint authority {0:?} is neither `live` nor `rebuilding`")]
    InvalidAuthority(String),

    /// The batch was begun on a different store instance.
    ///
    /// [`CommitError::ForeignBatch`](happenstance_core::CommitError::ForeignBatch)
    /// and its `reset` sibling carry this for those two operations;
    /// [`rollback`](happenstance_core::ProjectionStore::rollback) returns the
    /// store's own error type and so needs its own variant. The batch is consumed
    /// either way — the refusal is how a caller learns it was holding the wrong
    /// one, on the call that was meant to be the cleanup.
    ///
    /// A `sqlx::Transaction` would have been unforgeable and needed no such
    /// variant. This adapter's batch is a buffer, for the reason the module
    /// documentation gives, and a buffer is exactly as forgeable as
    /// `happenstance-sqlite`'s — so it carries the same stamp and the same
    /// refusal.
    #[error("the batch was begun on a different store instance")]
    ForeignBatch,

    /// A statement's values do not match the placeholders its text uses.
    ///
    /// `declared` is the highest `$n` in the statement's text — quoted strings,
    /// quoted identifiers, dollar-quoted bodies and comments are skipped — and
    /// `supplied` is how many values were bound beside it. `statement` is the
    /// statement's zero-based position in the batch: in queue order for a
    /// [`PostgresProjectionBatch`](crate::projection_store::PostgresProjectionBatch),
    /// in issue order for a
    /// [`LivePostgresBatch`](crate::live_projection_store::LivePostgresBatch).
    ///
    /// Refused before anything is sent (ADR-0084). The server on its own
    /// refuses only too few values. A surplus it accepts on a connection that
    /// prepares the text for the first time, and the statement it then caches
    /// refuses every later correct call of that text on that connection.
    ///
    /// The variant is `#[non_exhaustive]`, so a caller matches it with `..` and
    /// it can gain a field without a break.
    #[error(
        "statement {statement} binds {supplied} values, and its text uses placeholders up to ${declared}"
    )]
    #[non_exhaustive]
    ParameterCount {
        /// The statement's zero-based position in the batch.
        statement: usize,
        /// The highest `$n` its text uses.
        declared: usize,
        /// How many values were bound.
        supplied: usize,
    },

    /// A statement would end the transaction that carries the batch and its
    /// checkpoint: a `COMMIT`, an `END`, an `ABORT`, a `PREPARE TRANSACTION`, or
    /// a `ROLLBACK` that is not back to a savepoint.
    ///
    /// Refused before it is sent. The server would run it, and would answer the
    /// store's own `COMMIT` afterwards with a warning and not an error, so a
    /// commit whose rows were gone would report success. `statement` counts as
    /// it does in [`ParameterCount`](Self::ParameterCount).
    #[error("statement {statement} would end the store's transaction")]
    #[non_exhaustive]
    EndsTransaction {
        /// The statement's zero-based position in the batch.
        statement: usize,
    },

    /// A statement issued into this live batch was refused before it reached
    /// the server, so the batch can only be rolled back.
    ///
    /// The server aborts its own transaction on a statement it refuses. It never
    /// saw this one, so the adapter marks the batch instead: every later
    /// [`execute`](crate::live_projection_store::LivePostgresBatch::execute),
    /// and `commit` and `reset`, report this.
    #[error(
        "a statement in this batch was refused before it reached the server, so the batch cannot commit"
    )]
    Poisoned,
}
