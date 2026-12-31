//! What one push holds in memory (#591): one write group of heavily tagged
//! events, and the wasm memory that reading, decoding and ingesting it takes.
//!
//! `sync_http::ENVELOPE_ALLOWANCE` decides how large a request body may be, and
//! a group over it can't be halved, so the edge that sent it stops. The
//! allowance has to admit what a device's store accepts and stay far from the
//! 128 MB a deployed isolate has. Local `workerd` does not enforce that figure,
//! so the growth is measured, as [`pull_memory`](crate::pull_memory) measures a
//! pull, and with the same under-counts.
//!
//! The body is put together by the test and not here. A batch built in this
//! instance would leave its memory grown before the push was measured, so
//! [`one`] encodes a group of one event at a time and `test/push-memory.test.ts`
//! joins them.

use core::cell::RefCell;
use core::fmt;

use happenstance_cloudflare::happenstance_sync::wire::Route;
use happenstance_cloudflare::happenstance_sync::{
    Classify, EventGroup, Exchange, FailureClass, PeerLimits, PushBatch, RemoteError,
    RemoteSyncPeer, ReplicatedEvent, SyncPeer,
};
use happenstance_core::{
    Event, EventId, InvalidEventType, InvalidTag, RecordedAt, SequencePosition, StoreId, Tag, Tags,
};

/// The store every event here says it came from.
const ORIGIN: StoreId = StoreId::from_bytes([0x91; 16]);

/// Why a group was not encoded.
#[derive(Debug)]
pub enum EncodeFault {
    /// The harness's own event was refused.
    Event(InvalidEventType),
    /// One of its tags was refused.
    Tag(InvalidTag),
    /// The client refused the push before sending it.
    Client(RemoteError<NeverSent>),
    /// The client read an acknowledgement nobody sent.
    Acknowledged,
}

impl fmt::Display for EncodeFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Event(err) => write!(f, "the harness's event: {err}"),
            Self::Tag(err) => write!(f, "the harness's tag: {err}"),
            Self::Client(err) => write!(f, "the client: {err}"),
            Self::Acknowledged => f.write_str("a push that was never sent was acknowledged"),
        }
    }
}

impl core::error::Error for EncodeFault {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Event(err) => Some(err),
            Self::Tag(err) => Some(err),
            Self::Client(err) => Some(err),
            Self::Acknowledged => None,
        }
    }
}

/// An exchange that keeps the request it is handed and answers nothing: the
/// way to a push's bytes, since the encoder is the sync crate's own.
#[derive(Debug, Default)]
struct Kept(RefCell<Option<Vec<u8>>>);

/// The answer [`Kept`] gives every request.
#[derive(Debug, Clone, Copy)]
pub struct NeverSent;

impl fmt::Display for NeverSent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("kept, never sent")
    }
}

impl core::error::Error for NeverSent {}

impl Classify for NeverSent {
    fn class(&self) -> FailureClass {
        FailureClass::Stop
    }
}

impl Exchange for Kept {
    type Error = NeverSent;

    async fn exchange(&self, _route: Route, request: Vec<u8>) -> Result<Vec<u8>, Self::Error> {
        self.0.replace(Some(request));
        Err(NeverSent)
    }
}

/// A push of one group as [`RemoteSyncPeer`] encodes it: the one event at
/// `position` carrying `tags` tags of `tag_len` bytes, or no event at all
/// without a position.
///
/// # Errors
///
/// [`EncodeFault`] if the contract refuses the event, as it does for a tag over
/// 255 bytes.
pub async fn one(
    position: Option<SequencePosition>,
    tags: usize,
    tag_len: usize,
) -> Result<Vec<u8>, EncodeFault> {
    let events = match position {
        Some(position) => vec![tagged(position, tags, tag_len)?],
        None => Vec::new(),
    };
    let batch = PushBatch::new(vec![EventGroup::new(None, events)]);
    let peer = RemoteSyncPeer::new(Kept::default(), PeerLimits::minimum());
    match peer.push(&batch).await {
        Ok(_) => Err(EncodeFault::Acknowledged),
        // Always refused, since `Kept` answers nothing. The bytes it kept are
        // the result; without them the client refused before sending.
        Err(refusal) => peer.exchange().0.take().ok_or(EncodeFault::Client(refusal)),
    }
}

/// One event as another store minted it.
fn tagged(
    position: SequencePosition,
    tags: usize,
    tag_len: usize,
) -> Result<ReplicatedEvent, EncodeFault> {
    let tags = (0..tags)
        .map(|n| Tag::new(format!("{n:0>tag_len$}")))
        .collect::<Result<Tags, _>>()
        .map_err(EncodeFault::Tag)?;
    let event = Event::new("HeavilyTagged", vec![0x01])
        .map_err(EncodeFault::Event)?
        .with_tags(tags);
    Ok(ReplicatedEvent::new(
        EventId::new(ORIGIN, position),
        RecordedAt::from_millis(1_800_000_000_000),
        event,
    ))
}
