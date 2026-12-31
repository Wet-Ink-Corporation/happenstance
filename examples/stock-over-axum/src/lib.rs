//! A small web service: two commands, a query, and each error as a status code.
//!
//! [`router`] is all of it. It takes any event store whose futures are `Send`,
//! so `main.rs` serves it from Postgres and the tests serve it from memory.
//!
//! | Request | Answer |
//! |---|---|
//! | `POST /stock/{sku}/received` with `{"quantity": 5}` | `201` |
//! | `POST /stock/{sku}/sold` with `{"quantity": 3}` | `201`, or `409` if there is not enough |
//! | `GET /stock/{sku}` | `200` with `{"on_hand": 2}` |
//!
//! A product code that is not one is a `400`, and a quantity that is not a
//! positive number is a `422`. Both are refused before a handler runs, by the
//! types in its signature.

use std::error::Error;
use std::io::Write;
use std::num::NonZeroU32;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use happenstance::bytes::Bytes;
use happenstance::{
    Boundary, Codec, CodecError, CommandError, CommandOutcome, DecisionModel, DomainEvent,
    EventType, InvalidTag, Retry, SendEventStore, Tag, Tags, commit, read_decision_model,
};
use serde::{Deserialize, Serialize};

/// How many times a command reads, decides and appends before it gives up.
const ATTEMPTS: Retry = Retry::attempts(NonZeroU32::MIN.saturating_add(4));

/// The whole service, over a store you have already opened.
///
/// `SendEventStore` and not `EventStore`: axum moves each request to whichever
/// thread is free, so a handler's future has to be `Send`, and with it the
/// store's. The other bounds are what sharing one store between threads takes.
///
/// The store goes behind an `Arc` because axum clones the state for every
/// request, and not every store is cheap to clone.
pub fn router<S>(store: S) -> Router
where
    S: SendEventStore<Error: Send + Sync> + Send + Sync + 'static,
{
    Router::new()
        .route("/stock/{sku}", get(on_hand::<S>))
        .route("/stock/{sku}/received", post(receive::<S>))
        .route("/stock/{sku}/sold", post(sell::<S>))
        .with_state(Arc::new(store))
}

// ---------------------------------------------------------------------------
// The handlers
// ---------------------------------------------------------------------------

/// The body of both commands. Zero is refused by the type.
#[derive(Debug, Clone, Copy, Deserialize)]
struct Amount {
    quantity: NonZeroU32,
}

/// What the query answers.
#[derive(Debug, Clone, Copy, Serialize)]
struct Holding {
    on_hand: u64,
}

async fn receive<S>(
    State(store): State<Arc<S>>,
    Path(sku): Path<Sku>,
    Json(amount): Json<Amount>,
) -> Result<StatusCode, Failure>
where
    S: SendEventStore<Error: Send + Sync> + Send + Sync + 'static,
{
    let received = commit(&*store, OnHand::of(&sku), ATTEMPTS, |_: &OnHand| {
        Ok::<_, OutOfStock>(vec![Stock::Received {
            sku: sku.clone(),
            quantity: amount.quantity,
        }])
    })
    .await?;
    Ok(status_of(received))
}

/// Sells what is there. The append carries a condition over the events the
/// decision read, so two requests for the last one cannot both succeed.
async fn sell<S>(
    State(store): State<Arc<S>>,
    Path(sku): Path<Sku>,
    Json(amount): Json<Amount>,
) -> Result<StatusCode, Failure>
where
    S: SendEventStore<Error: Send + Sync> + Send + Sync + 'static,
{
    let sold = commit(&*store, OnHand::of(&sku), ATTEMPTS, |stock: &OnHand| {
        let wanted = amount.quantity;
        if stock.quantity < u64::from(wanted.get()) {
            return Err(OutOfStock {
                held: stock.quantity,
                wanted,
            });
        }
        Ok(vec![Stock::Sold {
            sku: sku.clone(),
            quantity: wanted,
        }])
    })
    .await?;
    Ok(status_of(sold))
}

/// Both commands always append, so `Nothing` does not happen here. A command
/// that finds its work already done answers with it.
const fn status_of(outcome: CommandOutcome) -> StatusCode {
    match outcome {
        CommandOutcome::Committed(_) => StatusCode::CREATED,
        CommandOutcome::Nothing => StatusCode::OK,
    }
}

/// Folds one product's events, with the model the commands decide on.
///
/// It reads that product's events and no others, which is quick while each
/// product has a few thousand. A list of every product wants a read model.
async fn on_hand<S>(
    State(store): State<Arc<S>>,
    Path(sku): Path<Sku>,
) -> Result<Json<Holding>, Failure>
where
    S: SendEventStore<Error: Send + Sync> + Send + Sync + 'static,
{
    let mut stock = OnHand::of(&sku);
    let query = stock.query().map_err(Failure::unexpected)?;
    let (events, _) = read_decision_model(&*store, &query)
        .await
        .map_err(Failure::unexpected)?;
    for event in &events {
        stock
            .absorb(event, &happenstance::Json)
            .map_err(Failure::unexpected)?;
    }
    Ok(Json(Holding {
        on_hand: stock.quantity,
    }))
}

// ---------------------------------------------------------------------------
// Errors as status codes
// ---------------------------------------------------------------------------

/// What a handler here can fail with, by what the caller should do about it.
///
/// Not `CommandError` itself: a type of this crate may implement axum's
/// `IntoResponse`, and Rust refuses that for a type and a trait that both come
/// from elsewhere. It also keeps the store's type out of the handlers'
/// signatures.
#[derive(Debug, thiserror::Error)]
enum Failure {
    /// The rule said no. Asking again gives the same answer.
    #[error(transparent)]
    Refused(OutOfStock),
    /// Other writers got there first every time. Asking again may work.
    #[error("this product is busy, try again")]
    Busy,
    /// Anything else. The caller is told only that it happened.
    #[error("something went wrong here")]
    Unexpected(#[source] Box<dyn Error + Send + Sync>),
}

impl Failure {
    fn unexpected(error: impl Error + Send + Sync + 'static) -> Self {
        Self::Unexpected(Box::new(error))
    }
}

/// `?` in a handler goes through here.
///
/// Three answers, because a caller can do three things about them. The last
/// arm takes the rest together, since `CommandError` may gain variants.
impl<E> From<CommandError<E, OutOfStock>> for Failure
where
    E: Error + Send + Sync + 'static,
{
    fn from(error: CommandError<E, OutOfStock>) -> Self {
        match error {
            CommandError::Refused(refusal) => Self::Refused(refusal),
            CommandError::Exhausted { .. } => Self::Busy,
            other => Self::unexpected(other),
        }
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let status = match &self {
            Self::Refused(_) => StatusCode::CONFLICT,
            Self::Busy => StatusCode::SERVICE_UNAVAILABLE,
            Self::Unexpected(error) => {
                log(error.as_ref());
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        (status, self.to_string()).into_response()
    }
}

/// Writes an error and its causes where an operator looks.
///
/// Stands in for whatever your service logs with. If stderr is closed there is
/// nowhere left to say so, which is why the result is dropped.
fn log(error: &(dyn Error + 'static)) {
    let mut line = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        line.push_str(": ");
        line.push_str(&error.to_string());
        cause = error.source();
    }
    drop(writeln!(std::io::stderr().lock(), "{line}"));
}

// ---------------------------------------------------------------------------
// The domain
// ---------------------------------------------------------------------------

/// A product code, checked once and carried with the tag its events are found
/// by.
///
/// axum builds it from the path through `serde`, so `try_from` is what turns a
/// bad code into a `400`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
struct Sku {
    name: String,
    tag: Tag,
}

impl Sku {
    fn scope(&self) -> Tags {
        [self.tag.clone()].into_iter().collect()
    }
}

impl TryFrom<String> for Sku {
    type Error = InvalidTag;

    fn try_from(name: String) -> Result<Self, InvalidTag> {
        let tag = Tag::key_value("sku", &name)?;
        Ok(Self { name, tag })
    }
}

impl From<Sku> for String {
    fn from(sku: Sku) -> Self {
        sku.name
    }
}

#[derive(Debug, Serialize, Deserialize)]
enum Stock {
    Received { sku: Sku, quantity: NonZeroU32 },
    Sold { sku: Sku, quantity: NonZeroU32 },
}

const RECEIVED: EventType = EventType::from_static("StockReceived");
const SOLD: EventType = EventType::from_static("StockSold");

impl DomainEvent for Stock {
    const EVENT_TYPES: &'static [EventType] = &[RECEIVED, SOLD];

    fn event_type(&self) -> EventType {
        match self {
            Self::Received { .. } => RECEIVED,
            Self::Sold { .. } => SOLD,
        }
    }

    fn tags(&self) -> Tags {
        match self {
            Self::Received { sku, .. } | Self::Sold { sku, .. } => sku.scope(),
        }
    }

    fn encode<C: Codec>(&self, codec: &C) -> Result<Bytes, CodecError> {
        codec.encode(self)
    }

    fn decode<C: Codec>(codec: &C, _: &EventType, data: &Bytes) -> Result<Self, CodecError> {
        codec.decode(data)
    }
}

/// How much of one product there is, folded from its events.
#[derive(Debug, Clone)]
struct OnHand {
    scope: Tags,
    quantity: u64,
}

impl OnHand {
    fn of(sku: &Sku) -> Self {
        Self {
            scope: sku.scope(),
            quantity: 0,
        }
    }
}

impl DecisionModel for OnHand {
    type Event = Stock;

    fn scope(&self) -> &Tags {
        &self.scope
    }

    fn apply(&mut self, event: Stock) {
        self.quantity = match event {
            Stock::Received { quantity, .. } => {
                self.quantity.saturating_add(u64::from(quantity.get()))
            }
            Stock::Sold { quantity, .. } => self.quantity.saturating_sub(u64::from(quantity.get())),
        };
    }
}

/// Why a sale was refused.
#[derive(Debug, thiserror::Error)]
#[error("{held} on hand, {wanted} wanted")]
struct OutOfStock {
    held: u64,
    wanted: NonZeroU32,
}
