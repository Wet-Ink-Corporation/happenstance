//! The server half of a network peer: envelope bytes in, envelope bytes out.
//!
//! [`serve_sync`] is what a transport mounts. It knows nothing of HTTP, sockets
//! or Durable Objects: the transport receives a body, says which
//! [`Route`] it came in on, and sends back what this returns. Everything
//! between — the version check, the decode, the store, the encode — is here,
//! once, so every transport answers with the same bytes.

use alloc::vec::Vec;
use core::convert::Infallible;

use crate::classify::{Classify, FailureClass};
use crate::ingest::IngestStore;
use crate::peer::{PeerLimits, Pulled, PushBatch, SyncPeer};
use crate::runner::Adjudicate;
use crate::store_peer::{ForeignToken, StorePeerError, StoreResume, StoreSyncPeer};
use crate::wire::{CodecError, PullRequest, PushSize, ResumeToken, Route, decode, encode};
use crate::write_group::WriteGroupStore;

/// Answers one request through `peer`, and returns the reply's bytes.
///
/// `request` is the body exactly as it arrived: a postcard
/// [`Envelope`](crate::wire::Envelope) holding a
/// [`PullRequest`] on [`Route::Pull`] or a [`PushBatch`] on [`Route::Push`].
/// The reply is an envelope holding a [`Pulled<ResumeToken>`](Pulled) or an
/// [`Ack`](crate::Ack). Which message a buffer holds is the transport's to say
/// (ADR-0097); a body sent on the wrong route can be refused as malformed, or
/// can decode as the other message, and only the transport can prevent that.
///
/// The token a pull answers with is [`StoreResume`]'s text form, so the client
/// hands back what this minted and nothing else is ever asked to read it.
///
/// # What the transport owns
///
/// **The size of `request`.** It is untrusted and fully buffered by the time it
/// arrives here, so the cap belongs where it is read: a transport refuses a
/// body much larger than the peer's
/// [`max_batch_bytes`](crate::PeerLimits::max_batch_bytes) before calling this.
///
/// What a push holds is checked here, before it is decoded: more events than
/// [`max_batch_events`](crate::PeerLimits::max_batch_events), or more parts
/// than [`max_batch_parts`](crate::PeerLimits::max_batch_parts), is refused as
/// [`Split`](FailureClass::Split). So the memory a push takes is bounded by the
/// body and the limits, whatever its shape.
///
/// **Turning an error into a reply.** There is no error message in the wire
/// set, so a transport maps [`ServeError::class`](Classify::class) to whatever
/// its client can classify again — for HTTP, say, `Transient` to 503, `Split`
/// to 413, `Park` to 422 and `Stop` to 400 — and the client's
/// [`Exchange`](crate::Exchange) error reports that class back.
///
/// # Errors
///
/// * [`ServeError::Codec`] if the request is not an envelope this build reads:
///   another format version, or malformed bytes.
/// * [`ServeError::Token`] if a pull resumes from a token no store peer minted.
/// * [`ServeError::Peer`] if the peer refuses or fails, as
///   [`StoreSyncPeer`]'s pull and push document.
pub async fn serve_sync<S, I>(
    peer: &StoreSyncPeer<S, I>,
    route: Route,
    request: &[u8],
) -> Result<Vec<u8>, ServeError<S::Error, I::Error>>
where
    S: WriteGroupStore,
    I: IngestStore,
{
    serve_sync_adjudicated(peer, route, request).await
}

/// [`serve_sync`] through a store peer that judges what it is pushed: one
/// request answered through `peer`, whose merge rule `A` lands each pushed
/// group with its compensation (SY-7, SY-10).
///
/// What a hub served over a transport mounts when it is the adjudicator of
/// what its spokes push: build the peer with
/// [`StoreSyncPeer::with_adjudicator`] and serve it here. A sibling rather
/// than a third type parameter on [`serve_sync`], so code that names
/// `serve_sync::<S, I>` keeps compiling. Every other word of [`serve_sync`]'s
/// documentation holds here, and the bytes are the same.
///
/// # Errors
///
/// As [`serve_sync`], and [`ServeError::Peer`] holding
/// [`StorePeerError::Adjudicate`] if the rule cannot judge a push, with
/// nothing written.
pub async fn serve_sync_adjudicated<S, I, A>(
    peer: &StoreSyncPeer<S, I, A>,
    route: Route,
    request: &[u8],
) -> Result<Vec<u8>, ServeError<S::Error, I::Error, A::Error>>
where
    S: WriteGroupStore,
    I: IngestStore,
    A: Adjudicate,
{
    match route {
        Route::Pull => {
            let request: PullRequest = decode(route, request)?;
            let from = request
                .from
                .as_ref()
                .map(StoreResume::try_from)
                .transpose()?;
            let pulled = peer.pull(from.as_ref()).await.map_err(ServeError::Peer)?;
            // A literal, not `new` and builders: a field added to `Pulled` is a
            // compile error here until this carries it onto the wire.
            let reply = Pulled {
                batch: pulled.batch,
                resume: ResumeToken::from(pulled.resume),
                waiting: pulled.waiting,
                responder: pulled.responder,
            };
            Ok(encode(route, &reply)?)
        }
        Route::Push => {
            admit_size(&peer.limits(), decode(route, request)?).map_err(ServeError::Peer)?;
            let batch: PushBatch = decode(route, request)?;
            let ack = peer.push(&batch).await.map_err(ServeError::Peer)?;
            Ok(encode(route, &ack)?)
        }
    }
}

/// Refuses a push by what it would hold, before it is decoded (#707).
///
/// Both counts, because neither bounds the memory alone: a guard is two bytes
/// on the wire and no event, and an event is the largest part by far. Both are
/// `Split`. An event over `max_event_bytes` in such a push is found once a
/// split has brought the push within them.
const fn admit_size<R, W, A>(
    limits: &PeerLimits,
    PushSize { events, parts }: PushSize,
) -> Result<(), StorePeerError<R, W, A>> {
    if events > limits.max_batch_events {
        return Err(StorePeerError::TooManyEvents {
            actual: events,
            limit: limits.max_batch_events,
        });
    }
    let limit = limits.max_batch_parts();
    if parts > limit {
        return Err(StorePeerError::TooManyParts {
            actual: parts,
            limit,
        });
    }
    Ok(())
}

/// Why [`serve_sync`] or [`serve_sync_adjudicated`] could not answer.
///
/// Generic over the store's read error `R`, its ingest error `W` and the
/// peer's merge rule's error `A`, as [`StorePeerError`] is, and bounded
/// nowhere on the enum, so it is `Send` exactly when they are. `A` defaults
/// to [`Infallible`], so `ServeError<R, W>` is still [`serve_sync`]'s error.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ServeError<R, W, A = Infallible> {
    /// The request did not decode, or the reply did not encode. The codec error
    /// states the class: `Park` for a newer version, otherwise `Stop`.
    #[error(transparent)]
    Codec(#[from] CodecError),

    /// A pull resumed from a token no store peer minted.
    /// [`Stop`](FailureClass::Stop).
    #[error(transparent)]
    Token(#[from] ForeignToken),

    /// The peer refused or failed; its error states the class.
    #[error(transparent)]
    Peer(StorePeerError<R, W, A>),
}

impl<R: Classify, W: Classify, A: Classify> Classify for ServeError<R, W, A> {
    fn class(&self) -> FailureClass {
        match self {
            Self::Codec(error) => error.class(),
            Self::Token(error) => error.class(),
            Self::Peer(error) => error.class(),
        }
    }
}

/// Bodies of more parts than a peer decodes (#707). What each shape takes in
/// memory is measured in `harness/workerd/test/push-memory.test.ts`; that it is
/// refused before it is decoded is held here.
#[cfg(all(test, feature = "memory"))]
mod tests {
    use alloc::format;
    use alloc::vec::Vec;

    use happenstance_core::{
        Event, EventId, MemoryStoreError, RecordedAt, SequencePosition, StoreId, Tag, Tags,
    };

    use super::{ServeError, admit_size, serve_sync};
    use crate::store_peer::{StorePeerError, StoreSyncPeer};
    use crate::wire::{FORMAT_VERSION, PushSize, Route, encode};
    use crate::write_group::GroupOrderError;
    use crate::{
        Ack, Classify, EventGroup, FailureClass, MemoryIngestStore, PeerLimits, PushBatch,
        ReplicatedEvent,
    };

    type Refusal = ServeError<GroupOrderError, MemoryStoreError>;

    /// `body` served as a push to a peer of the smallest limits.
    async fn push(body: &[u8]) -> Result<Vec<u8>, Refusal> {
        let store = || MemoryIngestStore::with_store_id(StoreId::from_bytes([0xB1; 16]));
        serve_sync(
            &StoreSyncPeer::with_limits(store(), store(), PeerLimits::minimum()),
            Route::Push,
            body,
        )
        .await
    }

    /// A push's bytes up to the count of its groups.
    fn head() -> Vec<u8> {
        postcard::to_stdvec(&FORMAT_VERSION).expect("a number encodes")
    }

    fn length(count: usize) -> Vec<u8> {
        postcard::to_stdvec(&count).expect("a number encodes")
    }

    /// `limits`' own ceiling, which every body below passes by a little.
    fn over() -> usize {
        PeerLimits::minimum().max_batch_parts() + 1
    }

    async fn refused_by_its_parts(body: Vec<u8>) {
        let refusal = push(&body)
            .await
            .expect_err("over the parts a peer decodes");

        assert!(
            matches!(
                refusal,
                ServeError::Peer(StorePeerError::TooManyParts { limit, .. })
                    if limit == PeerLimits::minimum().max_batch_parts()
            ),
            "{refusal:?}"
        );
        assert_eq!(refusal.class(), FailureClass::Split);
    }

    fn event(tags: usize) -> ReplicatedEvent {
        let tags: Tags = (0..tags)
            .map(|n| Tag::new(format!("t{n}")).expect("a short tag is valid"))
            .collect();
        ReplicatedEvent::new(
            EventId::new(StoreId::from_bytes([0xA7; 16]), SequencePosition::FIRST),
            RecordedAt::from_millis(1),
            Event::new("T", Vec::new())
                .expect("a short type is valid")
                .with_tags(tags),
        )
    }

    #[tokio::test]
    async fn an_event_of_too_many_tags_is_refused() {
        let batch = PushBatch::new(Vec::from([EventGroup::new(
            None,
            Vec::from([event(over())]),
        )]));

        refused_by_its_parts(encode(Route::Push, &batch).expect("a batch encodes")).await;
    }

    /// One group whose guard is one query of many items, each of one type.
    #[tokio::test]
    async fn a_guard_of_too_many_query_items_is_refused() {
        let items = over() / 2;
        let body = [
            head(),
            // One group, a guard, one condition, and its query is a list.
            [1, 1, 1, 1].into(),
            length(items),
            // One type of one byte and no tags.
            [1, 1, b'T', 0].repeat(items),
            // No boundary, and no events.
            [0, 0].into(),
        ]
        .concat();

        refused_by_its_parts(body).await;
    }

    /// One group whose guard is many conditions, each matching every event.
    #[tokio::test]
    async fn a_guard_of_too_many_conditions_is_refused() {
        let body = [
            head(),
            [1, 1].into(),
            length(over()),
            [0, 0].repeat(over()),
            [0].into(),
        ]
        .concat();

        refused_by_its_parts(body).await;
    }

    #[tokio::test]
    async fn too_many_empty_groups_are_refused() {
        refused_by_its_parts([head(), length(over()), [0, 0].repeat(over())].concat()).await;
    }

    /// More events than the peer declared are refused by their count, before
    /// they are decoded: the last of these has an event type the decoder
    /// refuses, so an answer about it is an answer from the decoder.
    #[tokio::test]
    async fn too_many_events_are_refused_by_their_count_and_not_decoded() {
        let limit = PeerLimits::minimum().max_batch_events;
        let events = (0..=limit).map(|_| event(0)).collect();
        let batch = PushBatch::new(Vec::from([EventGroup::new(None, events)]));
        let mut body = encode(Route::Push, &batch).expect("a batch encodes");
        // The last event ends in its type's length, the type, and three zeros:
        // no payload, no tags and no metadata. An empty type takes one byte off.
        body.truncate(body.len() - 5);
        body.extend([0, 0, 0, 0]);

        let refusal = push(&body).await.expect_err("one event too many");

        assert!(
            matches!(
                refusal,
                ServeError::Peer(StorePeerError::TooManyEvents { actual, limit: declared })
                    if actual == limit + 1 && declared == limit
            ),
            "{refusal:?}"
        );
    }

    /// Both limits are the most that is taken, not the first that is refused:
    /// 4,096 parts for each of 128 events.
    #[test]
    fn a_push_at_a_limit_is_admitted_and_one_past_it_is_not() {
        let admit = |events, parts| -> Result<(), StorePeerError<(), ()>> {
            admit_size(&PeerLimits::minimum(), PushSize { events, parts })
        };

        assert!(matches!(admit(128, 524_288), Ok(())));
        assert!(matches!(
            admit(128, 524_289),
            Err(StorePeerError::TooManyParts {
                actual: 524_289,
                limit: 524_288
            })
        ));
        assert!(matches!(
            admit(129, 0),
            Err(StorePeerError::TooManyEvents {
                actual: 129,
                limit: 128
            })
        ));
    }

    /// The bound is not one an honest store meets: every event a push may
    /// carry, each at the most tags a store in this workspace takes.
    ///
    /// Rejects a bound per event set at one store's ceiling.
    #[tokio::test]
    async fn the_most_heavily_tagged_push_a_store_can_hold_lands() {
        let events: Vec<_> = (1..=PeerLimits::minimum().max_batch_events)
            .map(|position| ReplicatedEvent {
                id: EventId::new(
                    StoreId::from_bytes([0xA7; 16]),
                    u64::try_from(position)
                        .ok()
                        .and_then(SequencePosition::new)
                        .expect("not zero"),
                ),
                ..event(1_024)
            })
            .collect();
        let sent = u64::try_from(events.len()).expect("128");
        let batch = PushBatch::new(Vec::from([EventGroup::new(None, events)]));

        let reply = push(&encode(Route::Push, &batch).expect("a batch encodes"))
            .await
            .expect("no store's push is refused");

        let ack: Ack = crate::wire::decode(Route::Push, &reply).expect("an acknowledgement");
        assert_eq!(ack.appended, sent);
    }
}
