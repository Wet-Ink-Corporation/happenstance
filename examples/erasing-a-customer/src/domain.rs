//! Customers and their orders: the events, the decision, and the commands.

use anyhow::Result;
use happenstance::bytes::Bytes;
use happenstance::{
    Codec, CodecError, CommandError, DecisionModel, DomainEvent, EventType, InvalidTag, Retry, Tag,
    Tags, commit,
};
use happenstance_sqlite::event_store::{SqliteEventStore, SqliteEventStoreError};
use serde::{Deserialize, Serialize};

use crate::keys::{KeyRing, Sealed};

/// How many times a command may be attempted.
const ATTEMPTS: u32 = 3;

/// A customer's id, validated once into the tag their events carry.
///
/// Opaque on purpose. A tag is stored as it is, indexed and synced, and no key
/// covers it, so an email address here could never be erased.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct CustomerId {
    id: String,
    tag: Tag,
}

impl CustomerId {
    /// Validates `id` into its tag.
    pub(crate) fn new(id: &str) -> Result<Self, InvalidTag> {
        Ok(Self {
            id: id.to_owned(),
            tag: Tag::key_value("customer", id)?,
        })
    }

    /// The id as the application wrote it.
    pub(crate) fn as_str(&self) -> &str {
        &self.id
    }
}

impl TryFrom<String> for CustomerId {
    type Error = InvalidTag;

    fn try_from(id: String) -> Result<Self, InvalidTag> {
        Self::new(&id)
    }
}

impl From<CustomerId> for String {
    fn from(customer: CustomerId) -> Self {
        customer.id
    }
}

/// The personal details, which reach the log only as [`Sealed`] bytes.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Contact {
    /// The customer's name.
    pub(crate) name: String,
    /// Where to write to them.
    pub(crate) email: String,
}

/// Everything that can happen to a customer.
///
/// What a rule or a total needs is in the clear, and what names a person is
/// sealed. That split is the whole design: erasing removes only the second.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum Shop {
    /// A customer signed up.
    CustomerRegistered {
        /// Who.
        customer: CustomerId,
        /// Their [`Contact`], under their own key.
        contact: Sealed,
    },
    /// A customer ordered something.
    OrderPlaced {
        /// Who.
        customer: CustomerId,
        /// What it cost.
        amount: u32,
    },
    /// A customer asked to be forgotten, and their key is to be destroyed.
    CustomerErased {
        /// Who.
        customer: CustomerId,
    },
}

const CUSTOMER_REGISTERED: EventType = EventType::from_static("CustomerRegistered");
const ORDER_PLACED: EventType = EventType::from_static("OrderPlaced");
/// Read on its own by [`destroy_erased_keys`](crate::destroy_erased_keys).
pub(crate) const CUSTOMER_ERASED: EventType = EventType::from_static("CustomerErased");

impl Shop {
    /// Whose event this is.
    pub(crate) const fn customer(&self) -> &CustomerId {
        match self {
            Self::CustomerRegistered { customer, .. }
            | Self::OrderPlaced { customer, .. }
            | Self::CustomerErased { customer } => customer,
        }
    }
}

impl DomainEvent for Shop {
    const EVENT_TYPES: &'static [EventType] = &[CUSTOMER_REGISTERED, ORDER_PLACED, CUSTOMER_ERASED];

    fn event_type(&self) -> EventType {
        match self {
            Self::CustomerRegistered { .. } => CUSTOMER_REGISTERED,
            Self::OrderPlaced { .. } => ORDER_PLACED,
            Self::CustomerErased { .. } => CUSTOMER_ERASED,
        }
    }

    fn tags(&self) -> Tags {
        [self.customer().tag.clone()].into_iter().collect()
    }

    fn encode<C: Codec>(&self, codec: &C) -> Result<Bytes, CodecError> {
        codec.encode(self)
    }

    fn decode<C: Codec>(
        codec: &C,
        _event_type: &EventType,
        data: &Bytes,
    ) -> Result<Self, CodecError> {
        codec.decode(data)
    }
}

/// Why a decision refused.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Refusal {
    /// A customer signs up once.
    #[error("customer {customer} is already registered")]
    AlreadyRegistered {
        /// Who.
        customer: String,
    },
    /// Nobody by that id signed up.
    #[error("customer {customer} is not registered")]
    NotRegistered {
        /// Who.
        customer: String,
    },
    /// The customer was forgotten. Someone who comes back gets a new id.
    #[error("customer {customer} was erased")]
    Erased {
        /// Who.
        customer: String,
    },
}

/// Where a customer stands.
#[derive(Debug, Clone, Copy)]
enum Standing {
    /// No event names them.
    Unknown,
    /// Signed up.
    Registered,
    /// Signed up, then erased.
    Erased,
}

/// One customer, as a decision needs them. It opens nothing, so it folds the
/// same history before and after an erasure.
#[derive(Debug, Clone)]
struct Customer {
    scope: Tags,
    standing: Standing,
}

impl Customer {
    fn new(customer: &CustomerId) -> Self {
        Self {
            scope: [customer.tag.clone()].into_iter().collect(),
            standing: Standing::Unknown,
        }
    }

    /// Refuses unless the customer is registered and not erased.
    fn must_be_registered(&self, customer: &CustomerId) -> Result<(), Refusal> {
        let customer = customer.as_str().to_owned();
        match self.standing {
            Standing::Registered => Ok(()),
            Standing::Unknown => Err(Refusal::NotRegistered { customer }),
            Standing::Erased => Err(Refusal::Erased { customer }),
        }
    }
}

impl DecisionModel for Customer {
    type Event = Shop;

    fn scope(&self) -> &Tags {
        &self.scope
    }

    fn apply(&mut self, event: Self::Event) {
        match event {
            Shop::CustomerRegistered { .. } => self.standing = Standing::Registered,
            Shop::CustomerErased { .. } => self.standing = Standing::Erased,
            Shop::OrderPlaced { .. } => {}
        }
    }
}

/// Signs a customer up, with their details sealed before the append.
pub(crate) async fn register(
    events: &SqliteEventStore,
    keys: &mut KeyRing,
    customer: &CustomerId,
    contact: &Contact,
) -> Result<()> {
    let contact = keys.seal(customer.as_str(), contact)?;

    decide(events, customer, |known| {
        let id = || customer.as_str().to_owned();
        match known.standing {
            Standing::Unknown => Ok(Shop::CustomerRegistered {
                customer: customer.clone(),
                // Each attempt of the loop builds its own event.
                contact: contact.clone(),
            }),
            Standing::Registered => Err(Refusal::AlreadyRegistered { customer: id() }),
            Standing::Erased => Err(Refusal::Erased { customer: id() }),
        }
    })
    .await
}

/// Places an order.
pub(crate) async fn order(
    events: &SqliteEventStore,
    customer: &CustomerId,
    amount: u32,
) -> Result<()> {
    decide(events, customer, |known| {
        known.must_be_registered(customer)?;
        Ok(Shop::OrderPlaced {
            customer: customer.clone(),
            amount,
        })
    })
    .await
}

/// Records that a customer is to be forgotten. It destroys nothing itself.
pub(crate) async fn erase(events: &SqliteEventStore, customer: &CustomerId) -> Result<()> {
    decide(events, customer, |known| {
        known.must_be_registered(customer)?;
        Ok(Shop::CustomerErased {
            customer: customer.clone(),
        })
    })
    .await
}

/// Runs one decision about `customer`, and shows a refusal as itself.
async fn decide(
    events: &SqliteEventStore,
    customer: &CustomerId,
    decision: impl Fn(&Customer) -> Result<Shop, Refusal>,
) -> Result<()> {
    let attempts = Retry::attempts(ATTEMPTS.try_into()?);
    let outcome = commit(
        events,
        Customer::new(customer),
        attempts,
        |known: &Customer| decision(known).map(|event| vec![event]),
    );
    match outcome.await {
        Ok(_) => Ok(()),
        Err(CommandError::<SqliteEventStoreError, _>::Refused(refusal)) => Err(refusal.into()),
        Err(other) => Err(other.into()),
    }
}
