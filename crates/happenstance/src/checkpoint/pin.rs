//! The source pin: which event store a checkpoint's positions came from (PS-40).
//!
//! A position means something only inside the store that assigned it (ES-29,
//! SY-19), so a checkpoint resumed against another store skips that store's
//! events at or below it and applies the rest as though they followed. The
//! port stores a position per [`ProjectionId`] and nothing else, and it is
//! frozen (ADR-0063), so the store's identity rides in a second id beside the
//! main key, `name#digest`, as a position: a 63-bit mark of the [`StoreId`].

use core::fmt;

use happenstance_core::{
    Authority, Checkpoint, CommitError, ProjectionId, ProjectionStore, SequencePosition, StoreId,
};

use super::{ViewQueryMark, fnv1a64};
use crate::runner::{Progressed, ProjectionError};

/// A 63-bit fingerprint of a [`StoreId`], as the runner records it.
///
/// It is 64-bit FNV-1a over the identity's sixteen bytes, shifted right by
/// one, so it is at most `i64::MAX` and every SQL adapter in this workspace
/// stores it exactly: SQLite and Neon saturate a position above `i64::MAX`
/// and Postgres refuses one. A hash of zero becomes one, because a position
/// is never zero. Two different stores share a mark with odds of about one
/// in 2^63.
///
/// The field is private and there is no constructor from a raw `u64`: a mark
/// is made from a `StoreId`, or read out of a
/// [`ProjectionError::SourceChanged`]. To ask whether a candidate store is the
/// one a refusal recorded, compare `SourceMark::of(candidate)` with it.
///
/// ```
/// use happenstance::{SourceMark, StoreId};
///
/// let id = StoreId::from_bytes([0xab; 16]);
/// let mark = SourceMark::of(id);
/// assert_eq!(mark.to_string(), "518cb382aeca0efa");
/// assert!(mark.get() <= i64::MAX.unsigned_abs());
/// assert_eq!(mark, SourceMark::of(id), "the same store, the same mark");
/// ```
///
/// # What is promised
///
/// The function is a promise, as [`checkpoint_id`](crate::checkpoint_id)'s
/// digest is: changing it changes every recorded mark, and every view would
/// refuse its own store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SourceMark(SequencePosition);

impl SourceMark {
    /// The mark of `id`. Total: every identity has one.
    #[must_use]
    pub fn of(id: StoreId) -> Self {
        let bits = fnv1a64(&id.to_bytes()) >> 1;
        Self(SequencePosition::new(bits).unwrap_or(SequencePosition::FIRST))
    }

    /// The mark as a number, in `1..=i64::MAX`.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

impl fmt::Display for SourceMark {
    /// Sixteen lowercase hex digits, zero-padded, as a checkpoint id's digest.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.get())
    }
}

/// The three ids one projection's run reads and commits under, and the mark
/// the third one holds.
///
/// Derived together, by [`derive_keys`](super::derive_keys), so none of them
/// can follow a different query from the others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Keys {
    /// The checkpoint the read model's rows move with (PS-25).
    pub(crate) main: ProjectionId,
    /// The source pin, whose position is a [`SourceMark`] (PS-40).
    pub(crate) pin: ProjectionId,
    /// The name's query record, whose position is a [`ViewQueryMark`] (PS-42).
    pub(crate) record: ProjectionId,
    /// The mark of the query this run derived.
    pub(crate) query: ViewQueryMark,
}

/// Why binding a run to its source store stopped it.
///
/// Free of the event store's and the projection's error types, so both
/// runners share it and map it into their own [`ProjectionError`].
pub(crate) enum Bound<E> {
    /// Reading the record, the pin or the main checkpoint failed.
    Read(E),
    /// The name's record holds another query (PS-42).
    QueryChanged {
        record: ProjectionId,
        recorded: ViewQueryMark,
        found: ViewQueryMark,
    },
    /// The pin records another store.
    Changed {
        pin: ProjectionId,
        recorded: SourceMark,
        found: StoreId,
    },
    /// The main checkpoint reads as a rebuild in progress (PS-24).
    Rebuilding {
        checkpoint: ProjectionId,
        through: SequencePosition,
    },
    /// Opening the empty write set the record or the pin commits with failed.
    Begin(E),
    /// Committing the query record failed.
    RecordQuery(CommitError<E>),
    /// Committing the pin failed.
    Record(CommitError<E>),
}

impl<W> Bound<W>
where
    W: core::error::Error + 'static,
{
    /// The runner's arm for this stop. Nothing was read from the event store
    /// and nothing applied, so the progress is the default.
    pub(crate) fn into_error<R, A>(self) -> ProjectionError<R, W, A>
    where
        R: core::error::Error + 'static,
        A: core::error::Error + 'static,
    {
        match self {
            Self::Read(source) => ProjectionError::Checkpoint(source),
            Self::QueryChanged {
                record,
                recorded,
                found,
            } => ProjectionError::QueryChanged {
                record,
                recorded,
                found,
            },
            Self::RecordQuery(source) => ProjectionError::RecordQuery(source),
            Self::Changed {
                pin,
                recorded,
                found,
            } => ProjectionError::SourceChanged {
                pin,
                recorded,
                found,
            },
            Self::Rebuilding {
                checkpoint,
                through,
            } => ProjectionError::Rebuilding {
                checkpoint,
                through,
            },
            Self::Begin(source) => ProjectionError::Begin {
                progress: Progressed::default(),
                source,
            },
            Self::Record(source) => ProjectionError::RecordSource(source),
        }
    }
}

/// Binds a run to the store it reads, and returns the position to resume
/// after, or `None` to start from the beginning.
///
/// The name's query record is read first, and another query's mark stops the
/// run (PS-42). It comes first because the two ids below are this query's
/// own: under a changed query both read as a view that never ran, and neither
/// can say otherwise. The pin is next, and another store's mark stops the
/// run. The main checkpoint is last, and a rebuild in progress stops it too.
/// Each stop has written nothing and read no further.
///
/// Only then are a missing record and a missing pin written, each with an
/// empty commit (PS-21), **before** anything is read from the event store:
/// for a fresh view, and for a checkpoint an earlier release wrote without
/// one, which this adopts (ADR-0109, ADR-0131). A rebuild somebody else is
/// running is not adopted, because nothing here says which store it reads.
///
/// It returns a position rather than a [`Checkpoint`] so that neither runner
/// can be handed a rebuild: both commit [`Authority::Live`], and resuming one
/// would mark a half-built read model ready to serve.
///
/// Pinning first is the order that fails safe: a crash between the pin and
/// the first chunk leaves a pin over `NeverRun`, which resumes against the
/// same store and refuses another. The reverse would leave a checkpoint
/// without a pin, which the next run would adopt for whichever store it was
/// handed.
pub(crate) async fn bind_source<St: ProjectionStore>(
    models: &St,
    keys: &Keys,
    found: StoreId,
) -> Result<Option<SequencePosition>, Bound<St::Error>> {
    let last_query = mark_at(models, &keys.record).await.map_err(Bound::Read)?;
    if let Some(last_query) = last_query
        && last_query != keys.query.position()
    {
        return Err(Bound::QueryChanged {
            record: keys.record.clone(),
            recorded: ViewQueryMark::recorded(last_query),
            found: keys.query,
        });
    }

    let mark = SourceMark::of(found);
    let recorded = mark_at(models, &keys.pin).await.map_err(Bound::Read)?;
    if let Some(recorded) = recorded
        && recorded != mark.0
    {
        return Err(Bound::Changed {
            // Owned, because the error outlives the borrow of `keys`.
            pin: keys.pin.clone(),
            recorded: SourceMark(recorded),
            found,
        });
    }

    let resume_after = match models.checkpoint(&keys.main).await.map_err(Bound::Read)? {
        Checkpoint::Live { through } => Some(through),
        Checkpoint::Rebuilding { through } => {
            return Err(Bound::Rebuilding {
                checkpoint: keys.main.clone(),
                through,
            });
        }
        // `NeverRun` is not position zero and not *"caught up"*: the replay
        // starts at the beginning of what the query selects. So does a state
        // `#[non_exhaustive]` adds later, which this build cannot name.
        _ => None,
    };

    if last_query.is_none() {
        let empty = models.begin().await.map_err(Bound::Begin)?;
        models
            .commit(empty, &keys.record, keys.query.position(), Authority::Live)
            .await
            .map_err(Bound::RecordQuery)?;
    }
    if recorded.is_none() {
        let empty = models.begin().await.map_err(Bound::Begin)?;
        models
            .commit(empty, &keys.pin, mark.0, Authority::Live)
            .await
            .map_err(Bound::Record)?;
    }
    Ok(resume_after)
}

/// The mark committed under `id`, or `None` if nothing was.
async fn mark_at<St: ProjectionStore>(
    models: &St,
    id: &ProjectionId,
) -> Result<Option<SequencePosition>, St::Error> {
    Ok(match models.checkpoint(id).await? {
        // The authority says nothing here: the runner writes a mark `Live`,
        // and it is the same mark whoever committed it.
        Checkpoint::Live { through } | Checkpoint::Rebuilding { through } => Some(through),
        // `NeverRun`, and whatever `#[non_exhaustive]` adds later.
        _ => None,
    })
}
