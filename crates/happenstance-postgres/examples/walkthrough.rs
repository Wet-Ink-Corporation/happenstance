//! An application on Postgres, end to end: a pool, the migrations, a command
//! and a read model.
//!
//! ```console
//! DATABASE_URL=postgres://user:password@localhost/scratch \
//!     cargo run -p happenstance-postgres --example walkthrough --features projection-store
//! ```
//!
//! It creates its tables in whatever schema the connection resolves to and
//! leaves them there, so point it at a scratch database. A second run starts
//! from the stock the first one left.
//!
//! # What it does not show
//!
//! Two defects are open in this adapter, and a program with one writer meets
//! neither. Under concurrent writers a projection can miss an event for good
//! ([#570](https://github.com/Wet-Ink-Corporation/happenstance/issues/570)), and
//! a condition can fail to see another writer
//! ([#571](https://github.com/Wet-Ink-Corporation/happenstance/issues/571)). The
//! README's *Known issues* says what to do until they are fixed.

use std::error::Error;
use std::io::Write;
use std::num::{NonZeroU32, NonZeroUsize};
use std::time::Duration;

use happenstance::bytes::Bytes;
use happenstance::{
    Chunk, Codec, CodecError, CommandError, CommandOutcome, DecisionModel, Delivered, DomainEvent,
    EventType, InvalidTag, Json, Projection, ProjectionId, Retry, SequencePosition, Source, Tag,
    Tags, commit, run_projection,
};
use happenstance_postgres::error::{PostgresEventStoreError, PostgresProjectionStoreError};
use happenstance_postgres::event_store::PostgresEventStore;
use happenstance_postgres::migration;
use happenstance_postgres::projection_store::{
    PgParam, PostgresProjectionBatch, PostgresProjectionStore,
};
use happenstance_postgres::sqlx::{self, PgPool};

/// How many times a command reads, decides and appends before it gives up.
const ATTEMPTS: Retry = Retry::attempts(NonZeroU32::MIN.saturating_add(4));

/// How many events one commit of the read model covers.
const CHUNK: NonZeroUsize = NonZeroUsize::MIN.saturating_add(99);

/// How many times [`catch_up`] looks for an event it is owed, and how long it
/// waits between looks.
const POLLS: u32 = 100;
const POLL: Duration = Duration::from_millis(50);

/// The read model is the application's own table. The adapter migrates its
/// checkpoint table and nothing else.
const STOCK_TABLE: &str = "CREATE TABLE IF NOT EXISTS stock_on_hand (\
     sku text PRIMARY KEY, quantity bigint NOT NULL)";

/// `#[tokio::main]` enables the timer `sqlx` needs, and one runtime outlives
/// the pool whose connections belong to it.
#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let url = std::env::var("DATABASE_URL")
        .map_err(|error| format!("set DATABASE_URL to a scratch database: {error}"))?;
    let pool = PgPool::connect(&url).await?;

    let on_hand = run(&pool).await?;

    writeln!(
        std::io::stdout().lock(),
        "teapots on hand, from the read model: {on_hand}"
    )?;
    Ok(())
}

/// The whole program, against a pool that is already open.
///
/// Returns what the read model holds at the end.
///
/// # Errors
///
/// Any failure of the server or the adapter, and a decision that allowed what
/// it should have refused.
pub async fn run(pool: &PgPool) -> Result<i64, Box<dyn Error>> {
    // Both are idempotent, so running them at start-up is safe.
    migration::apply(pool).await?;
    migration::apply_projection(pool).await?;
    sqlx::query(STOCK_TABLE).execute(pool).await?;

    // Cloning a pool copies a handle, so the two stores share its connections.
    let events = PostgresEventStore::new(pool.clone());
    let views = PostgresProjectionStore::new(pool.clone());
    let teapot = Sku::new("teapot")?;

    // A `CommandOutcome` says whether anything was appended. Here it always is.
    let _received = receive(&events, &teapot, 5).await?;
    let sold = sell(&events, &teapot, 3).await?;

    // More than there can be: the decision refuses, and nothing is written.
    match sell(&events, &teapot, u32::MAX).await {
        Err(CommandError::Refused(OutOfStock { .. })) => {}
        Err(other) => return Err(other.into()),
        Ok(_) => return Err("sold stock that was not there".into()),
    }

    if let CommandOutcome::Committed(sold) = sold {
        catch_up(&events, &views, sold.position).await?;
    }

    let on_hand = sqlx::query_scalar("SELECT quantity FROM stock_on_hand WHERE sku = $1")
        .bind(teapot.name)
        .fetch_one(pool)
        .await?;
    Ok(on_hand)
}

// ---------------------------------------------------------------------------
// The events
// ---------------------------------------------------------------------------

/// A product code, checked once and carried with the tag its events are found
/// by.
///
/// `DomainEvent::tags` cannot fail and building a tag can, so the check happens
/// here, where a caller can still be told.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
struct Sku {
    name: String,
    tag: Tag,
}

impl Sku {
    fn new(name: impl Into<String>) -> Result<Self, InvalidTag> {
        let name = name.into();
        let tag = Tag::key_value("sku", &name)?;
        Ok(Self { name, tag })
    }

    fn scope(&self) -> Tags {
        [self.tag.clone()].into_iter().collect()
    }
}

impl TryFrom<String> for Sku {
    type Error = InvalidTag;

    fn try_from(name: String) -> Result<Self, InvalidTag> {
        Self::new(name)
    }
}

impl From<Sku> for String {
    fn from(sku: Sku) -> Self {
        sku.name
    }
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
enum Stock {
    Received { sku: Sku, quantity: u32 },
    Sold { sku: Sku, quantity: u32 },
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

// ---------------------------------------------------------------------------
// The commands
// ---------------------------------------------------------------------------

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
        match event {
            Stock::Received { quantity, .. } => {
                self.quantity = self.quantity.saturating_add(u64::from(quantity));
            }
            Stock::Sold { quantity, .. } => {
                self.quantity = self.quantity.saturating_sub(u64::from(quantity));
            }
        }
    }
}

/// Why a sale was refused.
#[derive(Debug, thiserror::Error)]
#[error("{held} on hand, {wanted} wanted")]
struct OutOfStock {
    held: u64,
    wanted: u32,
}

/// What a command here can fail with: the store's error, or the refusal.
type Failed = CommandError<PostgresEventStoreError, OutOfStock>;

async fn receive(
    events: &PostgresEventStore,
    sku: &Sku,
    quantity: u32,
) -> Result<CommandOutcome, Failed> {
    commit(events, OnHand::of(sku), ATTEMPTS, |_: &OnHand| {
        Ok(vec![Stock::Received {
            sku: sku.clone(),
            quantity,
        }])
    })
    .await
}

/// Sells what is there. The append carries a condition over the events the
/// decision read, and `commit` reads and decides again if it fails.
async fn sell(
    events: &PostgresEventStore,
    sku: &Sku,
    quantity: u32,
) -> Result<CommandOutcome, Failed> {
    commit(events, OnHand::of(sku), ATTEMPTS, |stock: &OnHand| {
        if stock.quantity < u64::from(quantity) {
            return Err(OutOfStock {
                held: stock.quantity,
                wanted: quantity,
            });
        }
        Ok(vec![Stock::Sold {
            sku: sku.clone(),
            quantity,
        }])
    })
    .await
}

// ---------------------------------------------------------------------------
// The read model
// ---------------------------------------------------------------------------

const STOCK_ON_HAND: ProjectionId = ProjectionId::from_static("stock_on_hand");

/// Stock per product, as rows an ordinary query can read.
#[derive(Debug)]
struct StockOnHand {
    id: ProjectionId,
    scope: Tags,
}

impl Projection for StockOnHand {
    type Event = Stock;
    type Store = PostgresProjectionStore;
    type Error = PostgresProjectionStoreError;

    fn id(&self) -> &ProjectionId {
        &self.id
    }

    fn scope(&self) -> &Tags {
        &self.scope
    }

    /// Adds to the row, and keeps no total of its own. The row and the
    /// checkpoint commit together, so each event is added once.
    async fn apply(
        &mut self,
        event: Delivered<Stock>,
        batch: &mut PostgresProjectionBatch,
    ) -> Result<(), PostgresProjectionStoreError> {
        let (sku, change) = match event.into_event() {
            Stock::Received { sku, quantity } => (sku, i64::from(quantity)),
            Stock::Sold { sku, quantity } => (sku, -i64::from(quantity)),
        };
        batch.push(
            "INSERT INTO stock_on_hand (sku, quantity) VALUES ($1, $2) \
             ON CONFLICT (sku) DO UPDATE \
             SET quantity = stock_on_hand.quantity + excluded.quantity",
            [PgParam::text(sku.name), PgParam::int8(change)],
        );
        Ok(())
    }
}

/// Runs the projection until it has applied the event at `target`.
///
/// One run is not enough on Postgres. A read stops below the oldest write
/// transaction still open anywhere on the server, so an event that has
/// committed can stay out of sight until an unrelated transaction ends.
async fn catch_up(
    events: &PostgresEventStore,
    views: &PostgresProjectionStore,
    target: SequencePosition,
) -> Result<(), Box<dyn Error>> {
    let mut stock = StockOnHand {
        id: STOCK_ON_HAND,
        scope: Tags::empty(),
    };
    for _ in 0..POLLS {
        // The checkpoint is pinned to this store's identity, read from the
        // store itself.
        let source = Source::new(events, events.store_id().await?);
        let done = run_projection(source, views, &mut stock, &Json, Chunk::of(CHUNK)).await?;
        if done.through >= Some(target) {
            return Ok(());
        }
        tokio::time::sleep(POLL).await;
    }
    Err("the read model did not catch up: is a transaction being held open?".into())
}
