//! What stands between a device's push and the slice store.

use happenstance::{EventId, EventStore, StoreId, Tag};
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
/// It asks two things of each event: that it carries the slice's tag, and that
/// it does not claim to be one the hub wrote. A hub that is handed such a claim
/// takes it for a sign that it was restored from a backup, and its edge stops
/// (SY-38), so one forged event would end the sync for everyone on the slice.
#[derive(Debug, Clone)]
pub struct Checked<S> {
    store: S,
    tag: Tag,
    hub: StoreId,
}

impl<S> Checked<S> {
    /// `store`, taking only what carries `tag` and was not minted by `hub`.
    pub const fn new(store: S, tag: Tag, hub: StoreId) -> Self {
        Self { store, tag, hub }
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
    /// An event of the hub's that the slice store holds already is no claim: a
    /// device whose edge was rebuilt can send back what it once pulled.
    async fn admits(&self, event: &ReplicatedEvent) -> Result<bool, <S as IngestStore>::Error> {
        if !event.event.tags().contains(&self.tag) {
            return Ok(false);
        }
        Ok(event.id.store() != self.hub || self.store.contains_event_id(event.id).await?)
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
    /// The push holds an event outside the slice, or one that claims to be the
    /// hub's. Nothing in the push was written.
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
