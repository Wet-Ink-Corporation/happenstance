//! What stands between a device's push and the slice store.

use happenstance::{Event, EventId, EventStore, StoreId, Tag};
use happenstance_sync::{
    Classify, FailureClass, IngestError, IngestGroup, IngestStore, Ingested, ReplicatedEvent,
    Watermark,
};

/// A store that takes a push only if the device may write every event in it.
///
/// Ingest itself never refuses an event for what it says (SY-1), so without
/// this a device could push anything into the slice store, and the hub's edge
/// would carry it into the hub. This is a question of permission, asked before
/// ingest. Whether the event was a good decision is still the hub's rule's to
/// judge, afterwards.
///
/// It asks three things of each event:
///
/// - It is in this slice and in no other: it carries the slice's tag, and no
///   second value under the same key. An event tagged for the shop and the
///   payroll would otherwise reach the payroll's devices from a shop's.
/// - It does not claim to be one the hub wrote. A hub that is handed such a
///   claim takes it for a sign that it was restored from a backup, and its edge
///   stops (SY-38), so one forged event would end the sync for the whole slice.
/// - The application says a device may write it. That is where an event type
///   only the server writes is kept out, and a payload the hub's rule could not
///   read.
///
/// It does not ask which device wrote an event. A device can push one under
/// another device's identity, and ingest then skips the event that device
/// really gave that position (SY-42). A server that knows each device's store
/// id can require it of every event the slice store does not hold.
#[derive(Debug, Clone)]
pub struct Checked<S> {
    store: S,
    tag: Tag,
    hub: StoreId,
    may_write: fn(&Event) -> bool,
}

impl<S> Checked<S> {
    /// `store`, taking what is tagged `tag` alone, was not minted by `hub`, and
    /// passes `may_write`.
    ///
    /// `may_write` is a plain function pointer and not a generic closure. It
    /// has nothing to capture here, and a type parameter would show up in the
    /// name of every type that holds a `Checked`.
    pub const fn new(store: S, tag: Tag, hub: StoreId, may_write: fn(&Event) -> bool) -> Self {
        Self {
            store,
            tag,
            hub,
            may_write,
        }
    }

    /// Whether `event` is one a device may have written itself.
    fn is_a_devices_own(&self, event: &ReplicatedEvent) -> bool {
        let tags = event.event.tags();
        // Tags are a set, so one value under the key is the slice's own.
        let here_alone = tags.contains(&self.tag)
            && self
                .tag
                .key()
                .is_none_or(|key| tags.values_of(key).count() == 1);
        here_alone && event.id.store() != self.hub && (self.may_write)(&event.event)
    }
}

// The two ports of one store share an error here, as they do in every adapter,
// so a failure of either read is one variant of `CheckedError`.
impl<S> Checked<S>
where
    S: IngestStore + EventStore<Error = <S as IngestStore>::Error>,
{
    /// Whether the device may push `event`.
    ///
    /// An event the slice store holds already always passes, because ingest
    /// skips it. A device whose edge was rebuilt sends back what it once pulled,
    /// the hub's events and reversals included.
    async fn admits(&self, event: &ReplicatedEvent) -> Result<bool, <S as IngestStore>::Error> {
        Ok(self.is_a_devices_own(event) || self.store.contains_event_id(event.id).await?)
    }
}

impl<S> IngestStore for Checked<S>
where
    S: IngestStore + EventStore<Error = <S as IngestStore>::Error>,
{
    type Error = CheckedError<<S as IngestStore>::Error>;

    async fn store_id(&self) -> Result<StoreId, Self::Error> {
        self.store.store_id().await.map_err(CheckedError::Store)
    }

    async fn ingest(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<Self::Error>> {
        for event in groups.iter().flat_map(|group| group.events) {
            let admitted = self
                .admits(event)
                .await
                .map_err(|error| IngestError::Store(CheckedError::Store(error)))?;
            if !admitted {
                return Err(IngestError::Store(CheckedError::NotAllowed {
                    id: event.id,
                }));
            }
        }
        self.store
            .ingest(groups)
            .await
            .map_err(|error| IngestError::Store(CheckedError::Ingest(error)))
    }

    async fn watermark(&self) -> Result<Watermark, Self::Error> {
        self.store.watermark().await.map_err(CheckedError::Store)
    }
}

/// Why a [`Checked`] store failed.
#[derive(Debug, thiserror::Error)]
pub enum CheckedError<E> {
    /// The push holds an event this device may not write. Nothing in the push
    /// was written.
    #[error("event {id} is not one this device may write")]
    NotAllowed {
        /// The first such event.
        id: EventId,
    },
    /// The store refused or failed the ingest.
    #[error(transparent)]
    Ingest(IngestError<E>),
    /// The store could not answer.
    #[error(transparent)]
    Store(E),
}

impl<E: Classify> Classify for CheckedError<E> {
    /// `Park` for a push that is not allowed: it can never land here, and the
    /// device should go on hearing what everyone else wrote. `Stop` would
    /// silence it in both directions. A device that should hear nothing more is
    /// refused at the door instead.
    fn class(&self) -> FailureClass {
        match self {
            Self::NotAllowed { .. } => FailureClass::Park,
            Self::Ingest(error) => error.class(),
            Self::Store(error) => error.class(),
        }
    }
}
