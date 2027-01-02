//! One projection brought up to date beside an append (#804).
//!
//! A plain `fn`, for a transaction whose callback cannot await. It is the
//! runner's own path over one short chunk: the same query, ids, refusals and
//! `apply`, so the rows it leaves are the rows a run would have left.

use core::pin::pin;
use core::task::{Context, Poll, Waker};

use happenstance_core::{
    Authority, Event, EventStore, ProjectionStore, ReadOptions, SequencePosition, collect,
};

use crate::boundary::AtLeastOneType;
use crate::checkpoint::{self, Bound};
use crate::codec::Codec;
use crate::runner::{
    Progressed, Projection, ProjectionError, Stopped, StoreError, Tally, apply_one,
    projection_query,
};
use crate::source::Source;

/// What [`project_appended`] did with the events it was told about.
///
/// Only [`Projected`](Self::Projected) moved the view. The other three are
/// ordinary, not errors: the append stands, and the runner brings the view up
/// to date as it would have without this call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "only `Projected` means the view shows the events just appended"]
#[non_exhaustive]
pub enum Appended {
    /// The view shows every event it wants, these included.
    Projected(Progressed),
    /// The projection wants none of these events. Nothing was read or written.
    Unaffected,
    /// The view has missed an earlier event, so it was left to the runner.
    Behind,
    /// The view is being rebuilt (PS-24), so it was left to whoever does that.
    Rebuilding {
        /// How far the rebuild says it has got.
        through: SequencePosition,
    },
}

/// Why [`project_appended`] stopped. The view is as it was.
///
/// The parameters are [`ProjectionError`]'s.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AppendedError<R, W, A>
where
    R: core::error::Error + 'static,
    W: core::error::Error + 'static,
    A: core::error::Error + 'static,
{
    /// What would have stopped a run stopped this, such as an event `apply`
    /// refused, or a query that is not the one the view was built with.
    #[error(transparent)]
    Stopped(#[from] ProjectionError<R, W, A>),

    /// A store, `apply` or `on_error` waited for something.
    ///
    /// Nothing can be waited for here, so the work was dropped where it
    /// stood. If it was a store's `commit` that waited, only that store can
    /// say whether it took effect: roll the transaction back.
    #[error("the projection waited, and a synchronous transaction cannot")]
    Waited,
}

/// [`project_appended`]'s result, over a store `S` and a projection `P`.
type Outcome<S, P> = Result<
    Appended,
    AppendedError<<S as EventStore>::Error, StoreError<P>, <P as Projection>::Error>,
>;

/// Applies the events just appended to one view, in the same transaction.
///
/// Call it after the append, inside the transaction that holds both, with the
/// events that were appended. The event, the view's rows and its checkpoint
/// then become durable together, and a read straight after is current. It
/// does not await, so it fits a synchronous transaction such as a Durable
/// Object's `transactionSync`.
///
/// It is [`run_projection`](crate::run_projection) over a few events. It
/// derives the query and the checkpoint id from the projection, reads the
/// events back from the log, and hands them to
/// [`apply`](Projection::apply) and [`on_error`](Projection::on_error). It
/// emits no `tracing` events, because what it commits is not durable until
/// the caller's transaction is.
///
/// # Beside a runner
///
/// It is a runner too, so the rule of one runner per view counts it. In a
/// Durable Object a run of the same view may be under way, even waiting in
/// its `apply`: everything there shares one thread. Over a store that other
/// threads or connections can write, take the lock the runner holds. Without
/// it, a save can land between a run's read of the checkpoint and its read
/// of the log, and its event is counted twice.
///
/// # When the view is behind
///
/// The events past the checkpoint are counted first. If there are more than
/// `appended` accounts for, the view has missed one, and this answers
/// [`Appended::Behind`] and applies nothing. Catching up here would put an
/// unbounded replay inside a save. It could also count an event twice, when a
/// run of the same view is waiting in its `apply` with that event in hand.
///
/// A view that has never run is not behind if nothing it wants came before.
///
/// # What `appended` is for
///
/// Counting, and skipping the work when the view wants none of them. What is
/// applied is always what the log holds, so no slice can make the checkpoint
/// pass an event that was not applied. But name only what this transaction
/// appended: a slice that names more can hide that the view is behind, and a
/// run waiting with the missed event then counts it again. After several
/// appends in one transaction, call it once with the events of all of them.
///
/// # The transaction is the caller's
///
/// Nothing here opens one round the append. If the append has committed
/// before this call, a crash between the two leaves the view behind, and a
/// run catches it up. If anything was awaited between them, a run of the same
/// view may hold the event already, and it would be counted twice.
///
/// # Errors
///
/// [`AppendedError::Stopped`] with the error a run would have given, except
/// that a rebuild in progress is [`Appended::Rebuilding`]. And
/// [`AppendedError::Waited`] if anything was not ready at once, which is any
/// store that talks to a server.
///
/// An error does not end the caller's transaction. Return it to take the
/// append back too, or carry on and leave the view to the runner. A changed
/// query ([`ProjectionError::QueryChanged`]) is an error for every event the
/// view wants until somebody rebuilds it, so returning that one stops those
/// saves.
///
/// # Example
///
/// In memory, where there is no transaction to open. In a Durable Object the
/// append and this call go inside one `transaction_sync`.
///
/// ```
/// # use happenstance::{bytes::Bytes, Codec, CodecError, DomainEvent};
/// # use happenstance::{Delivered, EventType, ProjectionId, Tags};
/// # use happenstance::{MemoryProjectionBatch, MemoryProjectionStore};
/// # use happenstance::MemoryProjectionStoreError;
/// use happenstance::{Appended, Event, EventStore, Json};
/// use happenstance::{MemoryEventStore, Projection, project_appended};
/// # #[derive(serde::Serialize, serde::Deserialize)]
/// # enum Seat { Taken }
/// # const TAKEN: EventType = EventType::from_static("SeatTaken");
/// # impl DomainEvent for Seat {
/// #     const EVENT_TYPES: &'static [EventType] = &[TAKEN];
/// #     fn event_type(&self) -> EventType { TAKEN }
/// #     fn tags(&self) -> Tags { Tags::empty() }
/// #     fn encode<C: Codec>(&self, c: &C) -> Result<Bytes, CodecError> {
/// #         c.encode(self)
/// #     }
/// #     fn decode<C: Codec>(c: &C, _: &EventType, d: &Bytes)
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
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// # let log = MemoryEventStore::new();
/// # let models = MemoryProjectionStore::new();
/// # let id = ProjectionId::new("seats_sold")?;
/// # let mut sold = Sold { id, scope: Tags::empty() };
/// let taken = [Event::new("SeatTaken", Json.encode(&Seat::Taken)?)?];
/// log.append(&taken, None).await?;
///
/// let source = (&log).into();
/// let view =
///     project_appended(source, &models, &mut sold, &Json, &taken)?;
///
/// assert!(matches!(view, Appended::Projected(_)));
/// assert_eq!(models.len(), 1);
/// # Ok(()) }
/// ```
pub fn project_appended<S, P, C>(
    source: Source<'_, S>,
    models: &P::Store,
    projection: &mut P,
    codec: &C,
    appended: &[Event],
) -> Outcome<S, P>
where
    S: EventStore,
    P: Projection,
    C: Codec,
{
    // One poll, with a waker that wakes nothing. Over stores that never wait
    // and an `apply` that only queues, one is all it takes. Otherwise the
    // future is dropped here, and the open write set with it.
    let work = pin!(beside(source, models, projection, codec, appended));
    match work.poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(outcome) => outcome,
        Poll::Pending => Err(AppendedError::Waited),
    }
}

/// [`project_appended`]'s work, still `async` because the ports are.
async fn beside<S, P, C>(
    source: Source<'_, S>,
    models: &P::Store,
    projection: &mut P,
    codec: &C,
    appended: &[Event],
) -> Outcome<S, P>
where
    S: EventStore,
    P: Projection,
    C: Codec,
{
    let () = AtLeastOneType::<P::Event>::CHECKED;
    let query = projection_query(projection).map_err(ProjectionError::Boundary)?;
    let wanted = appended
        .iter()
        .filter(|event| query.matches(event.event_type(), event.tags()))
        .count();
    if wanted == 0 {
        return Ok(Appended::Unaffected);
    }

    let keys =
        checkpoint::derive_keys(projection.id(), &query).map_err(ProjectionError::CheckpointId)?;
    let after = match checkpoint::bind_source(models, &keys, source.id()).await {
        Ok(after) => after,
        Err(Bound::Rebuilding { through, .. }) => return Ok(Appended::Rebuilding { through }),
        Err(stop) => return Err(stop.into_error().into()),
    };

    // One more than these events account for is enough to know that an earlier
    // one was missed, and it bounds what a long backlog costs a save.
    let mut options = ReadOptions::new().limit(wanted.saturating_add(1));
    if let Some(through) = after {
        let Some(next) = through.next() else {
            return Err(ProjectionError::KeySpaceExhausted { through }.into());
        };
        options = options.from(next);
    }
    let mut progress = Progressed::default();
    let pending = collect(source.events().read(&query, options))
        .await
        .map_err(|error| Stopped::Read(error).into_error(progress, None))?;
    if pending.len() > wanted {
        return Ok(Appended::Behind);
    }
    let Some(last) = pending.last().map(|event| event.position) else {
        // The view already shows them: this is a second call.
        return Ok(Appended::Projected(progress));
    };

    let mut batch = models
        .begin()
        .await
        .map_err(|source| ProjectionError::Begin { progress, source })?;
    let mut tally = Tally::default();
    for event in &pending {
        match apply_one(projection, codec, event, &mut batch).await {
            Ok(took) => tally.took(took),
            Err(stopped) => {
                let rollback = models.rollback(batch).await.err();
                return Err(stopped.into_error(progress, rollback).into());
            }
        }
    }
    models
        .commit(batch, &keys.main, last, Authority::Live)
        .await
        .map_err(|source| ProjectionError::Commit { progress, source })?;
    tally.credit(&mut progress, last);
    Ok(Appended::Projected(progress))
}
