//! The id a projection's checkpoint is read and committed under (PS-25).
//!
//! The runner does not key a checkpoint on the projection's name alone. It
//! keys it on the name and a digest of the query the projection derives, so
//! a projection whose query changes has a new checkpoint and never resumes
//! past events it was not handed. The name's own record says which query it
//! was last run with, and a run with another one stops (PS-42).

use happenstance_core::{
    InvalidProjectionId, InvalidQuery, MAX_PROJECTION_ID_LEN, ProjectionId, Query, QueryItem,
};

use crate::boundary::AtLeastOneType;
use crate::runner::{Projection, projection_query};

/// The digest's rendering: `@` and 16 lowercase hex digits.
const SUFFIX_LEN: usize = 1 + 16;

/// The longest projection name a derived checkpoint id can carry.
///
/// 238 bytes, so that the name, `@` and 16 hex digits fit
/// [`MAX_PROJECTION_ID_LEN`]'s 255 (ADR-0082 §D5). A longer name is refused
/// by [`checkpoint_id`], never truncated.
pub const MAX_CHECKPOINT_NAME_LEN: usize = MAX_PROJECTION_ID_LEN - SUFFIX_LEN;

/// Terminates each event type and each tag (ASCII US).
const US: u8 = 0x1F;
/// Terminates an item's type section (ASCII RS).
const RS: u8 = 0x1E;
/// Terminates an item (ASCII GS).
const GS: u8 = 0x1D;
/// The whole encoding of [`Query::All`] (ASCII FS).
const FS: u8 = 0x1C;

/// FNV-1a's 64-bit offset basis.
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a's 64-bit prime.
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Why a checkpoint id could not be derived.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InvalidCheckpointId {
    /// The projection's query could not be derived.
    ///
    /// Absorbed rather than unwrapped, as
    /// [`ProjectionError::Boundary`](crate::ProjectionError::Boundary) is.
    /// Reached only through an empty [`scopes`](Projection::scopes), as
    /// [`InvalidQuery::NoItems`]: a projection's event type declares at least
    /// one type, which is a compile-time check, so no item is unconstrained.
    #[error(transparent)]
    Query(#[from] InvalidQuery),
    /// The name is longer than [`MAX_CHECKPOINT_NAME_LEN`].
    ///
    /// Refused, never truncated: a truncated name would let two projections
    /// share one checkpoint.
    #[error(
        "a projection name must be at most {max} bytes to derive a checkpoint id, got {len}",
        max = MAX_CHECKPOINT_NAME_LEN
    )]
    NameTooLong {
        /// The rejected name's length, in bytes.
        len: usize,
    },
    /// [`ProjectionId::new`] refused the derived id.
    ///
    /// In practice a name that is itself a `sync/` watermark id, which no
    /// derived id may begin with (ADR-0082 §D5).
    #[error("the derived checkpoint id was refused")]
    Refused(#[source] InvalidProjectionId),
}

/// The id `run_projection` reads and commits this projection's checkpoint
/// under.
///
/// It is the projection's [`id`](Projection::id), its name, followed by `@`
/// and 16 lowercase hex digits: a digest of the [`Query`] the runner derives
/// from the projection's event types and [`scopes`](Projection::scopes). A
/// projection whose query changes therefore derives a new id, which reads
/// [`Checkpoint::NeverRun`], and cannot resume past events its old query
/// never nominated. The runner stops such a run rather than replay onto the
/// old rows, until the view is started again as [`query_checkpoint_id`]
/// shows.
///
/// Read a runner's checkpoint through this id. Reading it through
/// `projection.id()` reads a row the runner never writes.
///
/// ```
/// use happenstance::{bytes::Bytes, Codec, CodecError, DomainEvent};
/// use happenstance::{EventType, Tags, MemoryProjectionBatch};
/// use happenstance::{MemoryProjectionStore, MemoryProjectionStoreError};
/// use happenstance::{Delivered, Projection, ProjectionId};
/// use happenstance::checkpoint_id;
/// # use std::error::Error;
/// # fn main() -> Result<(), Box<dyn Error>> {
///
/// #[derive(serde::Serialize, serde::Deserialize)]
/// enum Seat { Taken }
///
/// const SEAT_TAKEN: EventType = EventType::from_static("SeatTaken");
/// impl DomainEvent for Seat {
///     const EVENT_TYPES: &'static [EventType] = &[SEAT_TAKEN];
///     fn event_type(&self) -> EventType { SEAT_TAKEN }
///     fn tags(&self) -> Tags { Tags::empty() }
///     fn encode<C: Codec>(&self, c: &C) -> Result<Bytes, CodecError> {
///         c.encode(self)
///     }
///     fn decode<C: Codec>(c: &C, _t: &EventType, d: &Bytes)
///         -> Result<Self, CodecError> { c.decode(d) }
/// }
///
/// struct Sold { id: ProjectionId, scope: Tags }
///
/// impl Projection for Sold {
///     type Event = Seat;
///     type Store = MemoryProjectionStore;
///     type Error = MemoryProjectionStoreError;
///     fn id(&self) -> &ProjectionId { &self.id }
///     fn scope(&self) -> &Tags { &self.scope }
///     async fn apply(
///         &mut self,
///         _: Delivered<Seat>,
///         _: &mut MemoryProjectionBatch,
///     ) -> Result<(), MemoryProjectionStoreError> {
///         Ok(())
///     }
/// }
///
/// let sold = Sold {
///     id: ProjectionId::new("seats_sold")?,
///     scope: Tags::empty(),
/// };
/// let key = checkpoint_id(&sold)?;
/// assert_eq!(key.as_str(), "seats_sold@f3ff331ff7883985");
/// # Ok(()) }
/// ```
///
/// # The encoding, and why it is injective
///
/// The digest is 64-bit FNV-1a over a byte encoding of the canonical query.
/// Each item is its event types in the item's sorted order, each followed by
/// ASCII US (`0x1F`); then RS (`0x1E`); then its tags in their sorted order,
/// each followed by US; then GS (`0x1D`). The query is its items' encodings,
/// deduplicated, sorted bytewise and concatenated, so neither item order nor
/// a repeated item changes the digest. [`Query::All`] is the one byte FS
/// (`0x1C`).
///
/// VT-14 keeps every control character out of every event type and tag, and
/// in UTF-8 a byte below `0x80` only ever encodes that ASCII character, so no
/// field contains a terminator. Each item therefore parses back uniquely, an
/// item ends at its only GS, so a concatenation of items parses back
/// uniquely, and FS begins no item. Two distinct canonical queries encode to
/// two distinct byte strings. Plain concatenation would not: it collides the
/// types `ab`, `c` with `a`, `bc`, and a type `x` with a tag `x`.
///
/// Terminators rather than length prefixes, because a `usize` length hashes
/// differently on `wasm32` and a 64-bit host, and the id must be the same on
/// both. One item over two types and two items over one type each match the
/// same events and digest differently. The runner derives one item per
/// [`scope`](Projection::scopes), each over every declared type, so it never
/// splits a scope's types across items, and the cost of the difference would
/// be a rebuild, never a wrong resume.
///
/// # Why FNV-1a, and what is promised
///
/// FNV-1a is a dozen lines and no dependency. It is not a cryptographic hash
/// and does not need to be one: nothing adversarial chooses the queries of
/// one projection name, and two of them collide with odds of about one in
/// 2^64. The function, the encoding and the `@` separator are a promise:
/// changing any of them changes every derived id, and every deployment would
/// rebuild every view.
///
/// # Adopting a checkpoint written under the bare name
///
/// A runner before this one committed under `projection.id()`, and that row
/// reads [`Checkpoint::NeverRun`] under the derived id, so the view rebuilds.
/// To keep its position instead, copy the old checkpoint across with an
/// empty commit, which PS-21 permits. Do it **only when the query did not
/// change**, and **before the new runner first runs**: adopting across a
/// changed query re-creates exactly the resume this id exists to prevent.
/// The orphaned bare-name row is harmless, and a
/// [`reset`](happenstance_core::ProjectionStore::reset) clears it.
///
/// ```
/// # use happenstance::{bytes::Bytes, Codec, CodecError, DomainEvent};
/// # use happenstance::{Event, EventStore, EventType, Json, Tags};
/// # use happenstance::{MemoryEventStore, MemoryProjectionBatch};
/// # use happenstance::{MemoryProjectionStore, MemoryProjectionStoreError};
/// # use happenstance::{Delivered, Projection, ProjectionId};
/// # use happenstance::{Authority, Checkpoint, Chunk, ProjectionStore};
/// # use happenstance::{checkpoint_id, run_projection};
/// # use std::error::Error;
/// # #[tokio::main] async fn main() -> Result<(), Box<dyn Error>> {
/// # #[derive(serde::Serialize, serde::Deserialize)]
/// # enum Seat { Taken }
/// # const SEAT_TAKEN: EventType = EventType::from_static("SeatTaken");
/// # impl DomainEvent for Seat {
/// #     const EVENT_TYPES: &'static [EventType] = &[SEAT_TAKEN];
/// #     fn event_type(&self) -> EventType { SEAT_TAKEN }
/// #     fn tags(&self) -> Tags { Tags::empty() }
/// #     fn encode<C: Codec>(&self, c: &C) -> Result<Bytes, CodecError> {
/// #         c.encode(self)
/// #     }
/// #     fn decode<C: Codec>(c: &C, _t: &EventType, d: &Bytes)
/// #         -> Result<Self, CodecError> { c.decode(d) }
/// # }
/// # struct Sold { id: ProjectionId, scope: Tags }
/// # impl Projection for Sold {
/// #     type Event = Seat;
/// #     type Store = MemoryProjectionStore;
/// #     type Error = MemoryProjectionStoreError;
/// #     fn id(&self) -> &ProjectionId { &self.id }
/// #     fn scope(&self) -> &Tags { &self.scope }
/// #     async fn apply(
/// #         &mut self,
/// #         _: Delivered<Seat>,
/// #         _: &mut MemoryProjectionBatch,
/// #     ) -> Result<(), MemoryProjectionStoreError> {
/// #         Ok(())
/// #     }
/// # }
/// let events = MemoryEventStore::new();
/// let taken = Event::new("SeatTaken", Json.encode(&Seat::Taken)?)?;
/// let written = events.append(&[taken], None).await?;
/// let models = MemoryProjectionStore::new();
/// let mut sold = Sold {
///     id: ProjectionId::new("seats_sold")?,
///     scope: Tags::empty(),
/// };
/// // What an earlier runner left behind, under the bare name.
/// let batch = models.begin().await?;
/// models.commit(batch, sold.id(), written, Authority::Live).await?;
///
/// // The adoption: the old position and authority, under the new id.
/// let key = checkpoint_id(&sold)?;
/// let (through, authority) = match models.checkpoint(sold.id()).await? {
///     Checkpoint::Live { through } => (through, Authority::Live),
///     Checkpoint::Rebuilding { through } => {
///         (through, Authority::Rebuilding)
///     }
///     _ => return Ok(()), // never run: nothing to adopt
/// };
/// let empty = models.begin().await?;
/// models.commit(empty, &key, through, authority).await?;
///
/// // The runner resumes where the old one stopped.
/// let chunk = Chunk::of(64.try_into()?);
/// let done =
///     run_projection((&events).into(), &models, &mut sold, &Json, chunk)
///         .await?;
/// assert_eq!(done.applied, 0);
/// # Ok(()) }
/// ```
///
/// # Errors
///
/// Returns [`InvalidCheckpointId::NameTooLong`] when the name is longer than
/// [`MAX_CHECKPOINT_NAME_LEN`], [`InvalidCheckpointId::Refused`] when the
/// name is a `sync/` watermark id, and [`InvalidCheckpointId::Query`] when
/// the projection's query cannot be derived, which is when its
/// [`scopes`](Projection::scopes) is empty.
///
/// [`Checkpoint::NeverRun`]: happenstance_core::Checkpoint::NeverRun
pub fn checkpoint_id<P: Projection>(projection: &P) -> Result<ProjectionId, InvalidCheckpointId> {
    // Reading the `const` is what evaluates it, as the runner does.
    let () = AtLeastOneType::<P::Event>::CHECKED;
    let query = projection_query(projection)?;
    derive(projection.id(), &query)
}

/// The id the runner pins this projection's source store under (PS-40).
///
/// It is [`checkpoint_id`] with `#` in place of `@`: the same name, the same
/// digest, the same length, so it refuses exactly what `checkpoint_id`
/// refuses. Its position is a [`SourceMark`] of the event store the
/// checkpoint was built from, recorded with an empty commit before the
/// first run reads anything. A run handed another store stops with
/// [`ProjectionError::SourceChanged`](crate::ProjectionError::SourceChanged).
///
/// # Re-pointing a view at another store
///
/// Reset the pin, and the next run records the store it is handed. Reset
/// the main checkpoint too, with the read model's deletes in the same batch,
/// when the view must be rebuilt from the new store's log: its rows were
/// built from the old one. A pin reset alone over a live checkpoint is an
/// adoption, which is right only when the new identity names the same log,
/// as after a restore that re-minted it.
///
/// ```
/// # use happenstance::{bytes::Bytes, Codec, CodecError, DomainEvent};
/// # use happenstance::{Event, EventStore, EventType, Json, Tags};
/// # use happenstance::{MemoryEventStore, MemoryProjectionBatch};
/// # use happenstance::{MemoryProjectionStore, MemoryProjectionStoreError};
/// # use happenstance::{Delivered, Projection, ProjectionId};
/// # use happenstance::{Chunk, ProjectionError, ProjectionStore};
/// # use happenstance::{checkpoint_id, run_projection};
/// use happenstance::source_checkpoint_id;
/// # use std::error::Error;
/// # #[tokio::main] async fn main() -> Result<(), Box<dyn Error>> {
/// # #[derive(serde::Serialize, serde::Deserialize)]
/// # enum Seat { Taken }
/// # const SEAT_TAKEN: EventType = EventType::from_static("SeatTaken");
/// # impl DomainEvent for Seat {
/// #     const EVENT_TYPES: &'static [EventType] = &[SEAT_TAKEN];
/// #     fn event_type(&self) -> EventType { SEAT_TAKEN }
/// #     fn tags(&self) -> Tags { Tags::empty() }
/// #     fn encode<C: Codec>(&self, c: &C) -> Result<Bytes, CodecError> {
/// #         c.encode(self)
/// #     }
/// #     fn decode<C: Codec>(c: &C, _t: &EventType, d: &Bytes)
/// #         -> Result<Self, CodecError> { c.decode(d) }
/// # }
/// # struct Sold { id: ProjectionId, scope: Tags }
/// # impl Projection for Sold {
/// #     type Event = Seat;
/// #     type Store = MemoryProjectionStore;
/// #     type Error = MemoryProjectionStoreError;
/// #     fn id(&self) -> &ProjectionId { &self.id }
/// #     fn scope(&self) -> &Tags { &self.scope }
/// #     async fn apply(
/// #         &mut self,
/// #         sale: Delivered<Seat>,
/// #         batch: &mut MemoryProjectionBatch,
/// #     ) -> Result<(), MemoryProjectionStoreError> {
/// #         batch.write(sale.id().to_string(), 1);
/// #         Ok(())
/// #     }
/// # }
/// let taken = Event::new("SeatTaken", Json.encode(&Seat::Taken)?)?;
/// let old = MemoryEventStore::new();
/// old.append(&[taken.clone()], None).await?;
/// let new = MemoryEventStore::new();
/// new.append(&[taken], None).await?;
///
/// let models = MemoryProjectionStore::new();
/// let mut sold = Sold {
///     id: ProjectionId::new("seats_sold")?,
///     scope: Tags::empty(),
/// };
/// let chunk = Chunk::of(64.try_into()?);
/// run_projection((&old).into(), &models, &mut sold, &Json, chunk).await?;
///
/// // Handed another store, the run refuses and touches nothing.
/// let refused = run_projection(
///     (&new).into(), &models, &mut sold, &Json, chunk,
/// ).await;
/// assert!(matches!(refused, Err(ProjectionError::SourceChanged { .. })));
///
/// // Re-point it: forget the pin, and rebuild the view from the start.
/// let pin = source_checkpoint_id(&sold)?;
/// models.reset(models.begin().await?, &pin).await?;
/// let mut rows = models.begin().await?;
/// rows.delete_all();
/// models.reset(rows, &checkpoint_id(&sold)?).await?;
///
/// let rebuilt = run_projection(
///     (&new).into(), &models, &mut sold, &Json, chunk,
/// ).await?;
/// assert_eq!(rebuilt.applied, 1);
/// # Ok(()) }
/// ```
///
/// # Errors
///
/// Exactly [`checkpoint_id`]'s.
pub fn source_checkpoint_id<P: Projection>(
    projection: &P,
) -> Result<ProjectionId, InvalidCheckpointId> {
    let () = AtLeastOneType::<P::Event>::CHECKED;
    let query = projection_query(projection)?;
    derive_keys(projection.id(), &query).map(|keys| keys.pin)
}

/// The id the runner records this projection's query under (PS-42).
///
/// It is the projection's name and `#query`, with no digest, so every query
/// the name is ever run with shares it. Its position is a [`ViewQueryMark`] of
/// the last one, recorded with an empty commit before the first run reads
/// anything. A run with another query stops with
/// [`ProjectionError::QueryChanged`](crate::ProjectionError::QueryChanged),
/// because it would otherwise replay the log onto the rows the old query
/// built. One name therefore has one query: give two projections that read
/// different things two names.
///
/// # Starting a view again under its new query
///
/// First stop every runner of the old query. Its checkpoint survives these
/// steps, so an old build that runs after them, before the new one has, is
/// taken for the view's owner and carries on over the emptied rows. For the
/// same reason, going back to the old build means taking the steps again from
/// that build. Then reset two ids, in this order:
///
/// 1. [`checkpoint_id`], in case this query has run before. Its old
///    checkpoint would make the next run skip events over an empty view.
/// 2. This id, with the read model's deletes in the same batch.
///
/// After a crash between the two, take both again before anything runs the
/// view. Until then a run is refused only if the record names another query.
///
/// ```
/// # use happenstance::{bytes::Bytes, Codec, CodecError, DomainEvent};
/// # use happenstance::{Event, EventStore, EventType, Json, Tags};
/// # use happenstance::{MemoryEventStore, MemoryProjectionBatch};
/// # use happenstance::{MemoryProjectionStore, MemoryProjectionStoreError};
/// # use happenstance::{Delivered, Projection, ProjectionId};
/// # use happenstance::{Chunk, ProjectionError, ProjectionStore};
/// # use happenstance::{checkpoint_id, run_projection};
/// use happenstance::query_checkpoint_id;
/// # use std::error::Error;
/// # #[tokio::main] async fn main() -> Result<(), Box<dyn Error>> {
/// # #[derive(serde::Serialize, serde::Deserialize)]
/// # struct Seat { row: String }
/// # const SEAT_TAKEN: EventType = EventType::from_static("SeatTaken");
/// # fn row(row: &str) -> Result<Tags, Box<dyn Error>> {
/// #     Ok(Tags::from_pairs([("row", row)])?)
/// # }
/// # impl DomainEvent for Seat {
/// #     const EVENT_TYPES: &'static [EventType] = &[SEAT_TAKEN];
/// #     fn event_type(&self) -> EventType { SEAT_TAKEN }
/// #     fn tags(&self) -> Tags { Tags::empty() }
/// #     fn encode<C: Codec>(&self, c: &C) -> Result<Bytes, CodecError> {
/// #         c.encode(self)
/// #     }
/// #     fn decode<C: Codec>(c: &C, _t: &EventType, d: &Bytes)
/// #         -> Result<Self, CodecError> { c.decode(d) }
/// # }
/// # struct Sold { id: ProjectionId, scope: Tags }
/// # impl Projection for Sold {
/// #     type Event = Seat;
/// #     type Store = MemoryProjectionStore;
/// #     type Error = MemoryProjectionStoreError;
/// #     fn id(&self) -> &ProjectionId { &self.id }
/// #     fn scope(&self) -> &Tags { &self.scope }
/// #     async fn apply(
/// #         &mut self,
/// #         sale: Delivered<Seat>,
/// #         batch: &mut MemoryProjectionBatch,
/// #     ) -> Result<(), MemoryProjectionStoreError> {
/// #         batch.write(sale.id().to_string(), 1);
/// #         Ok(())
/// #     }
/// # }
/// # let events = MemoryEventStore::new();
/// # for name in ["a", "b"] {
/// #     let seat = Json.encode(&Seat { row: name.into() })?;
/// #     let seat = Event::new("SeatTaken", seat)?.with_tags(row(name)?);
/// #     events.append(&[seat], None).await?;
/// # }
/// let models = MemoryProjectionStore::new();
/// let id = ProjectionId::new("seats_sold")?;
/// let chunk = Chunk::of(64.try_into()?);
/// let mut one_row = Sold { id: id.clone(), scope: row("a")? };
/// run_projection((&events).into(), &models, &mut one_row, &Json, chunk)
///     .await?;
///
/// // The next release widens the view, under the same name.
/// let mut sold = Sold { id, scope: Tags::empty() };
/// let refused =
///     run_projection((&events).into(), &models, &mut sold, &Json, chunk)
///         .await;
/// assert!(matches!(refused, Err(ProjectionError::QueryChanged { .. })));
///
/// // Start it again: this query's checkpoint, then the record and rows.
/// let empty = models.begin().await?;
/// models.reset(empty, &checkpoint_id(&sold)?).await?;
/// let mut rows = models.begin().await?;
/// rows.delete_all();
/// models.reset(rows, &query_checkpoint_id(&sold)?).await?;
///
/// let rebuilt =
///     run_projection((&events).into(), &models, &mut sold, &Json, chunk)
///         .await?;
/// assert_eq!(rebuilt.applied, 2);
/// # Ok(()) }
/// ```
///
/// # Keeping a view's place under a new name
///
/// A new name has no checkpoint, so its first run starts at the first event.
/// That is right over empty rows and wrong over a view's old ones, which it
/// would count twice. To rename a view whose query is unchanged, such as one
/// of two that shared a name, first stop every runner of the old name. Both
/// names write the same rows and nothing here compares two names, so two
/// builds that both run count every new event twice. Then, before the new
/// name first runs, make two empty commits:
///
/// 1. The new name's [`checkpoint_id`], at the position the old name's holds.
/// 2. The old name's, at the same position, as
///    [`Authority::Rebuilding`](crate::Authority::Rebuilding). An old build
///    that comes back then stops with
///    [`ProjectionError::Rebuilding`](crate::ProjectionError::Rebuilding), if
///    it runs `0.9.0` or later. An earlier release carries on, so never start
///    one again.
///
/// After a crash between the two, take both again before either name runs.
/// Going back to the old name is the same two steps with the names exchanged.
/// The first run under the new name records whichever event store it is given
/// ([`source_checkpoint_id`]), so give it the one the view was built from.
///
/// ```
/// # use happenstance::{bytes::Bytes, Codec, CodecError, DomainEvent};
/// # use happenstance::{Event, EventStore, EventType, Json, Tags};
/// # use happenstance::{MemoryEventStore, MemoryProjectionBatch};
/// # use happenstance::{MemoryProjectionStore, MemoryProjectionStoreError};
/// # use happenstance::{Delivered, Projection, ProjectionId};
/// use happenstance::{Authority, Checkpoint, ProjectionStore};
/// use happenstance::{Chunk, checkpoint_id, run_projection};
/// # use std::error::Error;
/// # #[tokio::main] async fn main() -> Result<(), Box<dyn Error>> {
/// # #[derive(serde::Serialize, serde::Deserialize)]
/// # struct Seat { row: String }
/// # const SEAT_TAKEN: EventType = EventType::from_static("SeatTaken");
/// # impl DomainEvent for Seat {
/// #     const EVENT_TYPES: &'static [EventType] = &[SEAT_TAKEN];
/// #     fn event_type(&self) -> EventType { SEAT_TAKEN }
/// #     fn tags(&self) -> Tags { Tags::empty() }
/// #     fn encode<C: Codec>(&self, c: &C) -> Result<Bytes, CodecError> {
/// #         c.encode(self)
/// #     }
/// #     fn decode<C: Codec>(c: &C, _t: &EventType, d: &Bytes)
/// #         -> Result<Self, CodecError> { c.decode(d) }
/// # }
/// # struct Sold { id: ProjectionId, scope: Tags }
/// # impl Projection for Sold {
/// #     type Event = Seat;
/// #     type Store = MemoryProjectionStore;
/// #     type Error = MemoryProjectionStoreError;
/// #     fn id(&self) -> &ProjectionId { &self.id }
/// #     fn scope(&self) -> &Tags { &self.scope }
/// #     async fn apply(
/// #         &mut self,
/// #         sale: Delivered<Seat>,
/// #         batch: &mut MemoryProjectionBatch,
/// #     ) -> Result<(), MemoryProjectionStoreError> {
/// #         batch.write(sale.id().to_string(), 1);
/// #         Ok(())
/// #     }
/// # }
/// # let events = MemoryEventStore::new();
/// # let seat = Json.encode(&Seat { row: "a".into() })?;
/// # events.append(&[Event::new("SeatTaken", seat)?], None).await?;
/// # let models = MemoryProjectionStore::new();
/// # let chunk = Chunk::of(64.try_into()?);
/// # let scope = Tags::empty();
/// let id = ProjectionId::new("orders")?;
/// let mut old = Sold { id, scope: scope.clone() };
/// # run_projection((&events).into(), &models, &mut old, &Json, chunk)
/// #     .await?;
/// let id = ProjectionId::new("orders_south")?;
/// let mut renamed = Sold { id, scope };
///
/// // Every runner of `old` has stopped.
/// let (from, to) = (checkpoint_id(&old)?, checkpoint_id(&renamed)?);
/// let reached = models.checkpoint(&from).await?;
/// let Checkpoint::Live { through } = reached else {
///     return Err("the old name has no finished view".into());
/// };
/// let empty = models.begin().await?;
/// models.commit(empty, &to, through, Authority::Live).await?;
/// let empty = models.begin().await?;
/// models.commit(empty, &from, through, Authority::Rebuilding).await?;
///
/// let next =
///     run_projection(
///         (&events).into(),
///         &models,
///         &mut renamed,
///         &Json,
///         chunk,
///     )
///     .await?;
/// assert_eq!(next.applied, 0, "it carried on, and applied nothing twice");
/// # Ok(()) }
/// ```
///
/// # A view with no record
///
/// Its first run records whatever query it runs with, so a changed query is
/// not caught there. Two kinds of view have none: one an earlier release
/// built, so do not change a query in the deploy that brings this in, and one
/// kept only by an application's own commits, which should run once through a
/// runner before its query changes.
///
/// # Errors
///
/// Exactly [`checkpoint_id`]'s.
pub fn query_checkpoint_id<P: Projection>(
    projection: &P,
) -> Result<ProjectionId, InvalidCheckpointId> {
    let () = AtLeastOneType::<P::Event>::CHECKED;
    let query = projection_query(projection)?;
    derive_keys(projection.id(), &query).map(|keys| keys.record)
}

/// The derivation the runner and [`checkpoint_id`] share.
///
/// # Errors
///
/// [`InvalidCheckpointId::NameTooLong`] past [`MAX_CHECKPOINT_NAME_LEN`], and
/// [`InvalidCheckpointId::Refused`] for whatever [`ProjectionId::new`] still
/// refuses after that check, which is only a reserved prefix.
pub(crate) fn derive(
    name: &ProjectionId,
    query: &Query,
) -> Result<ProjectionId, InvalidCheckpointId> {
    let digest = digest_for(name, query)?;
    with_separator(name, '@', digest)
}

/// The main key, the source pin and the query record, derived together.
///
/// The one derivation both runners call, so the ids always follow the same
/// query: a query change gives a new main key **and** a new pin, and a new
/// mark for the record, whose own id follows the name alone.
///
/// # Errors
///
/// As [`derive()`]: the pin is the same length as the main key, the record is
/// shorter, and all three pass the same door, so they refuse exactly what the
/// main key refuses.
pub(crate) fn derive_keys(name: &ProjectionId, query: &Query) -> Result<Keys, InvalidCheckpointId> {
    let digest = digest_for(name, query)?;
    Ok(Keys {
        main: with_separator(name, '@', digest)?,
        pin: with_separator(name, '#', digest)?,
        // `query` is not sixteen hex digits, so no pin is ever this id.
        record: ProjectionId::new(format!("{name}#query")).map_err(InvalidCheckpointId::Refused)?,
        query: ViewQueryMark::of(query),
    })
}

/// The query's digest, once the name is known to leave room for it.
fn digest_for(name: &ProjectionId, query: &Query) -> Result<u64, InvalidCheckpointId> {
    let len = name.as_str().len();
    if len > MAX_CHECKPOINT_NAME_LEN {
        return Err(InvalidCheckpointId::NameTooLong { len });
    }
    Ok(fnv1a64(&encode_query(query)))
}

/// `name`, the separator, and the digest as 16 lowercase hex digits.
fn with_separator(
    name: &ProjectionId,
    separator: char,
    digest: u64,
) -> Result<ProjectionId, InvalidCheckpointId> {
    // Through the checking door and no other: an unchecked one would let a
    // `sync/` watermark name mint an id in the replication namespace.
    ProjectionId::new(format!("{name}{separator}{digest:016x}"))
        .map_err(InvalidCheckpointId::Refused)
}

/// 64-bit FNV-1a over `bytes`.
///
/// The multiplication wraps because FNV is defined modulo 2^64: wrapping is
/// the function, not an overflow being hidden.
fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(FNV_OFFSET_BASIS, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
    })
}

/// One item's pinned encoding: `(type US)* RS (tag US)* GS`.
fn encode_item(item: &QueryItem) -> Vec<u8> {
    let mut out = Vec::new();
    for event_type in item.types() {
        out.extend_from_slice(event_type.as_str().as_bytes());
        out.push(US);
    }
    out.push(RS);
    for tag in item.tags() {
        out.extend_from_slice(tag.as_str().as_bytes());
        out.push(US);
    }
    out.push(GS);
    out
}

/// The query's pinned encoding.
///
/// FS for [`Query::All`]; otherwise its items' encodings, deduplicated,
/// sorted bytewise and concatenated.
fn encode_query(query: &Query) -> Vec<u8> {
    let Some(items) = query.items() else {
        return vec![FS];
    };
    let mut encoded: Vec<Vec<u8>> = items.iter().map(encode_item).collect();
    // The encoding is injective, so equal encodings are equal items and
    // deduplicating the bytes deduplicates the items.
    encoded.sort_unstable();
    encoded.dedup();
    encoded.concat()
}

mod query_record;
pub use query_record::ViewQueryMark;
mod pin;
pub use pin::SourceMark;
pub(crate) use pin::{Bound, Keys, bind_source};

#[cfg(test)]
mod tests;
