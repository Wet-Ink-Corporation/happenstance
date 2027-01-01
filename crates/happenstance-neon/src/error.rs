//! How a Neon-backed store fails.
//!
//! Five of the six variants correspond to a distinct thing that can go wrong on
//! a single HTTP round trip, and they are distinct because a caller acts
//! differently on each. The sixth,
//! [`InvalidPosition`](NeonError::InvalidPosition), is the impedance mismatch
//! between Postgres' signed `bigint` and
//! [`SequencePosition`](happenstance_core::SequencePosition)'s `NonZeroU64`.
//!
//! [`AppendError::ConditionViolated`](happenstance_core::AppendError::ConditionViolated)
//! is deliberately absent: the DCB concurrency signal is not an adapter failure
//! and lives in the contract crate's enum, not this one.

use serde::Deserialize;

/// The error body Neon's `/sql` endpoint returns when Postgres rejects a
/// statement.
///
/// The endpoint answers with a 4xx status and this JSON, so a SQL error is an
/// *answer*, not a transport failure. Preserving it structurally — rather than
/// stringifying it — is what lets a caller act on SQLSTATE `40001` (serialisation
/// failure, retry) differently from `23505` (unique violation, do not).
#[derive(Debug, Clone, Deserialize, thiserror::Error)]
#[error("{message}")]
#[non_exhaustive]
pub struct NeonSqlError {
    /// The primary human-readable message.
    pub message: String,
    /// The five-character SQLSTATE, when the endpoint supplied one.
    pub code: Option<String>,
    /// Postgres' `DETAIL`.
    pub detail: Option<String>,
    /// Postgres' `HINT`.
    pub hint: Option<String>,
    /// `ERROR`, `FATAL` or `PANIC`.
    pub severity: Option<String>,
}

impl NeonSqlError {
    /// SQLSTATE `40001`: the transaction was aborted because of what another one
    /// committed beside it. It wrote nothing, and may succeed if sent again.
    ///
    /// An append no longer meets it, because it runs at
    /// [`IsolationLevel::ReadCommitted`](crate::IsolationLevel). An ingest runs at
    /// `RepeatableRead`, and can when another delivers the same event at the
    /// same moment.
    pub fn is_serialization_failure(&self) -> bool {
        self.code.as_deref() == Some("40001")
    }

    /// SQLSTATE `23505`: a unique constraint was violated.
    pub fn is_unique_violation(&self) -> bool {
        self.code.as_deref() == Some("23505")
    }
}

/// How a Neon-backed store fails for its own reasons.
///
/// Generic over the transport's error so that the transport's own failure mode
/// survives intact rather than being flattened into a string — the crate does
/// not know whether it is wrapping a `reqwest::Error`, a `JsValue` stringified
/// by `wasm-bindgen`, or a test double.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum NeonError<E> {
    /// No HTTP answer was obtained: DNS, TLS, a rejected `fetch`, a timeout.
    ///
    /// The one variant on which a retry is *unsafe* without an idempotency key:
    /// a request that timed out may still have committed, and with no session
    /// there is nothing to ask.
    #[error("the SQL-over-HTTP round trip did not complete")]
    Transport(#[source] E),

    /// The endpoint answered with a non-2xx status and no parsable Neon error
    /// body — a gateway, an auth failure, a rate limit.
    #[error("the /sql endpoint answered with HTTP {status}")]
    Http {
        /// The status code.
        status: u16,
        /// As much of the body as was kept, truncated for the message.
        body: Box<str>,
    },

    /// Postgres rejected the statement, and said why.
    #[error(transparent)]
    Sql(#[from] NeonSqlError),

    /// The response body exceeded the endpoint's hard cap.
    ///
    /// A read asks for pages that fit, so what does not fit is one event, and
    /// this is terminal for the read that met it. Raise
    /// [`max_response_bytes`](crate::NeonConfig::max_response_bytes) if it was
    /// lowered; no smaller limit helps.
    #[error("the /sql response was {bytes} bytes, over the endpoint's {limit} byte cap")]
    ResponseTooLarge {
        /// The size that was refused.
        bytes: usize,
        /// [`MAX_RESPONSE_BYTES`](crate::MAX_RESPONSE_BYTES).
        limit: usize,
    },

    /// The body was 2xx JSON but not the shape this adapter asked for.
    #[error("the /sql response did not have the shape this adapter asked for")]
    MalformedResponse(#[source] serde_json::Error),

    /// A `position` column held a value `SequencePosition` cannot represent.
    ///
    /// The column is `bigint`, which is signed and admits zero, against a
    /// `NonZeroU64` — so the conversion is fallible and the failure has to be
    /// nameable. The rejected alternative is `unsigned_abs()`, which reads like a
    /// guard and turns a stored `-3` into position 3.
    #[error("the store returned position {value}, which is not a valid SequencePosition")]
    InvalidPosition {
        /// The rejected value.
        value: i64,
    },

    /// The response was well-formed JSON of the right *shape* and did not carry
    /// a column the decoder needs.
    ///
    /// Distinct from [`MalformedResponse`](Self::MalformedResponse), which is a
    /// `serde_json` failure against the wire types. This one is the adapter's own
    /// `SELECT` and its own decoder disagreeing, which is a bug in this crate
    /// rather than a drift at the endpoint — and the two send a reader to very
    /// different places.
    #[error("the /sql response carried no `{column}` column where this adapter expected one")]
    MissingColumn {
        /// The column the decoder asked for.
        column: &'static str,
    },

    /// A stored `event_type` no longer satisfies the contract's validation.
    ///
    /// Reachable only from a row this adapter did not write, or from validation
    /// tightening under a store that already holds data. A named variant rather
    /// than a panic, because the alternative to a variant is a panic in a
    /// library.
    #[error("a stored event type is not a valid EventType")]
    StoredEventType(#[source] happenstance_core::InvalidEventType),

    /// A stored tag no longer satisfies the contract's validation.
    #[error("a stored tag is not a valid Tag")]
    StoredTag(#[source] happenstance_core::InvalidTag),

    /// A row carries no `EventId`, so the store cannot say what it is.
    ///
    /// `origin_store` and `origin_position` are nullable because a replication
    /// ingest may hold rows minted elsewhere before this store stamps its own.
    /// A row *this* store wrote always has both — unless migration 1's
    /// `store_meta` row is absent, which is the reachable cause and is why this
    /// is not spelled as a decode failure.
    #[error("the event at position {position} carries no EventId; is the store_meta row present?")]
    UnstampedEvent {
        /// Where the unstamped row sits.
        position: u64,
    },

    /// An `origin_store` column held something other than sixteen bytes.
    #[error("a stored StoreId was {len} bytes, not 16")]
    MalformedIdentity {
        /// The length that was refused.
        len: usize,
    },

    /// A `bytea` column did not arrive as the base64 this adapter asked for.
    ///
    /// Every `SELECT` here spells `encode(col, 'base64')` explicitly, so this is
    /// the endpoint and this crate disagreeing rather than a caller's data being
    /// wrong.
    #[error("a bytea column did not decode as base64")]
    MalformedPayload,

    /// A projection batch was begun on a different store instance.
    ///
    /// `rollback` is the one method on the projection port whose error type is
    /// the *adapter's* rather than a dedicated enum, so the refusal
    /// [`CommitError::ForeignBatch`](happenstance_core::CommitError::ForeignBatch)
    /// and
    /// [`ResetError::ForeignBatch`](happenstance_core::ResetError::ForeignBatch)
    /// spell has to be nameable here too. The batch is consumed either way, on
    /// this error as on success. The refusal is how a caller learns it was
    /// holding the wrong one, on the call that was meant to be the cleanup,
    /// which is why it cannot be left unnamed.
    #[error("the batch was begun on a different store instance")]
    ForeignBatch,

    /// A projection batch holds a statement that would end the transaction it
    /// shares with its checkpoint: a `COMMIT`, an `END`, an `ABORT`, a `PREPARE
    /// TRANSACTION`, or a `ROLLBACK` that is not back to a savepoint.
    ///
    /// Refused before anything is sent.
    #[error("statement {statement} would end the store's transaction")]
    #[non_exhaustive]
    EndsTransaction {
        /// The statement's zero-based position in the batch.
        statement: usize,
    },

    /// A replicated event's origin position does not fit the `bigint` column
    /// that holds it.
    ///
    /// Refused rather than saturated, because on the ingest path a position is
    /// half an [`EventId`](happenstance_core::EventId): two such events from one
    /// origin would collapse onto one stored identity and the second would be
    /// counted as a re-delivery. Produced only by ingest, behind `sync`; the
    /// enum is `#[non_exhaustive]`, so the feature adds it additively.
    #[cfg(feature = "sync")]
    #[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
    #[error("origin position {position} does not fit this store's bigint column")]
    OriginPositionOutOfRange {
        /// The position the origin assigned.
        position: u64,
    },

    /// The store's meta table holds no identity row, so there is no identity
    /// to stamp an event, ingest or re-mint under. Migration 1 inserts it; its
    /// absence is a schema that was never migrated.
    ///
    /// An append and an ingest refuse with it, and write nothing, rather than
    /// committing rows with a NULL origin that no read could turn back into
    /// events ([`UnstampedEvent`](Self::UnstampedEvent)), and
    /// `NeonEventStore::remint_identity` refuses with it rather than creating
    /// the row. Not behind `sync`, because an append produces it in every
    /// build.
    #[error("the store's meta table holds no store_id row; was migration 1 applied?")]
    MissingIdentity,

    /// A stored write-group guard is not one this build's codec reads (#420):
    /// the bytes in `group_guard` on the group's first row, which only a
    /// damaged schema or a newer build's format holds. The group is not
    /// forwarded without it. Behind `sync`, for the reason
    /// [`OriginPositionOutOfRange`](Self::OriginPositionOutOfRange) is.
    #[cfg(feature = "sync")]
    #[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
    #[error("the stored guard of write group {first} could not be read back")]
    StoredGuard {
        /// The write group the guard belongs to.
        first: happenstance_core::SequencePosition,
        /// Why the codec refused it.
        #[source]
        source: happenstance_sync::write_group::GuardCodecError,
    },

    /// An ingested group's guard could not be encoded for storage (#420).
    /// Refused before the request is built, so nothing in the call was sent;
    /// the group has no position yet, so it is named by its index in the
    /// call. Behind `sync`, for the reason
    /// [`OriginPositionOutOfRange`](Self::OriginPositionOutOfRange) is.
    #[cfg(feature = "sync")]
    #[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
    #[error("the guard of ingested group {group} could not be encoded for storage")]
    UnstorableGuard {
        /// The group's index in the call.
        group: usize,
        /// Why the codec refused it.
        #[source]
        source: happenstance_sync::write_group::GuardCodecError,
    },

    /// The group read handed its page builder a row naming a write group it
    /// had already passed, so the log cannot be paged in whole groups. The read
    /// orders its rows by group, so no schema this adapter wrote produces one;
    /// a hand-edited `write_group` can. Behind `sync`, for the reason
    /// [`OriginPositionOutOfRange`](Self::OriginPositionOutOfRange) is.
    #[cfg(feature = "sync")]
    #[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
    #[error("the stored write groups are out of order")]
    GroupOrder(#[from] happenstance_sync::write_group::GroupOrderError),

    /// A batch answered with a different number of result sets than it sent
    /// statements (#131). The endpoint answers one result set per statement,
    /// so this is this crate and the endpoint disagreeing about the shape of
    /// an answer, and the same request fails the same way again. Declared
    /// last, so the lines above keep the numbers they are cited by.
    #[error("the /sql batch answered {actual} result set(s) where this adapter sent {expected}")]
    ResultSets {
        /// How many statements the request carried.
        expected: usize,
        /// How many result sets came back.
        actual: usize,
    },

    /// The database holds a schema a newer build migrated, so this build
    /// refuses to read or write it. The remedy is to deploy that build.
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
    /// Send [`migration::event_log_request`](crate::migration::event_log_request)
    /// to it. The store never migrates on its own, because a migration is the
    /// deployment's to time. The next call works once it is done.
    #[error(
        "the event log's schema is at {}, and this build requires version {required}; send \
         `migration::event_log_request` to it before deploying this build",
        found.map_or_else(|| "no recorded version".to_owned(), |found| format!("version {found}"))
    )]
    SchemaNeedsMigration {
        /// The version the database carries. `None` for a schema from before
        /// `0.9.0`, which recorded none, and for an empty one.
        found: Option<u32>,
        /// The version this build writes.
        required: u32,
    },
}
