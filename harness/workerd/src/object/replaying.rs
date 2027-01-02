//! The `/replay/...` routes: a projection replay with saves sent meanwhile (#806).
//!
//! - `seed?events=<n>` appends `n` deposits of 1.
//! - `save` appends one.
//! - `run?chunk=<n>[&pause_every=<n>][&fail_at=<n>][&alone]` runs the projection
//!   to the end of the log, `chunk` events to a commit, and answers how many it
//!   applied. With `pause_every` its `apply` sleeps before every `n`th event, as
//!   the guide tells an application to, and with `fail_at` it refuses the `n`th.
//! - `reset[?alone]` deletes the read model and its checkpoint.
//!
//!   With `alone` a run or a reset takes the guide's [`Turn`], and answers `busy`
//!   if another has it. Without it they can overlap.
//! - `total` answers the read model's sum.
//!
//! Status codes: 200 done, 400 a bad parameter, 404 an unknown route, 500 a
//! store or the runner failed.

use core::cell::Cell;
use core::error::Error;
use core::num::NonZeroUsize;
use core::str::FromStr;
use core::time::Duration;

use happenstance::bytes::Bytes;
use happenstance::{
    Chunk, Codec, CodecError, Delivered, DomainEvent, Json, Projection, Source, checkpoint_id,
    run_projection,
};
use happenstance_cloudflare::projection_store::{
    CloudflareBatch, CloudflareProjectionStore, CloudflareProjectionStoreError,
};
use happenstance_cloudflare::{CloudflareEventStore, SqlStorage, SqlValue};
use happenstance_core::{Event, EventStore, EventType, ProjectionId, ProjectionStore, Tags};
use worker::{Delay, Request, Response, Result, State, Url};

/// How a step fails: only its text is reported.
type Fault = Box<dyn Error>;

/// The events one append of a seed carries, under the store's 1,024.
const SEED_BATCH: usize = 1_000;

/// Long enough to be a real timer. A future that only wakes itself is polled
/// again in the same turn of the event loop, and no request gets in.
const PAUSE: Duration = Duration::from_millis(1);

const DEPOSITED: EventType = EventType::from_static("Deposited");

/// An amount paid in.
#[derive(Debug)]
struct Deposited(i64);

impl DomainEvent for Deposited {
    const EVENT_TYPES: &'static [EventType] = &[DEPOSITED];

    fn event_type(&self) -> EventType {
        DEPOSITED
    }

    fn tags(&self) -> Tags {
        Tags::empty()
    }

    fn encode<C: Codec>(&self, codec: &C) -> core::result::Result<Bytes, CodecError> {
        codec.encode(&self.0)
    }

    fn decode<C: Codec>(
        codec: &C,
        _: &EventType,
        data: &Bytes,
    ) -> core::result::Result<Self, CodecError> {
        codec.decode(data).map(Self)
    }
}

/// Everything paid in, added up: an event applied twice shows in it.
#[derive(Debug)]
struct Total {
    id: ProjectionId,
    scope: Tags,
    pause_every: Option<NonZeroUsize>,
    fail_at: Option<usize>,
    /// How many events this run was handed.
    seen: usize,
}

impl Total {
    fn new() -> Self {
        Self {
            id: ProjectionId::from_static("replay-total"),
            scope: Tags::empty(),
            pause_every: None,
            fail_at: None,
            seen: 0,
        }
    }
}

impl Projection for Total {
    type Event = Deposited;
    type Store = CloudflareProjectionStore;
    type Error = CloudflareProjectionStoreError;

    fn id(&self) -> &ProjectionId {
        &self.id
    }

    fn scope(&self) -> &Tags {
        &self.scope
    }

    async fn apply(
        &mut self,
        event: Delivered<Deposited>,
        batch: &mut CloudflareBatch,
    ) -> core::result::Result<(), CloudflareProjectionStoreError> {
        self.seen = self.seen.saturating_add(1);
        if let Some(every) = self.pause_every
            && self.seen.is_multiple_of(every.get())
        {
            Delay::from(PAUSE).await;
        }
        if self.fail_at == Some(self.seen) {
            let refused = std::io::Error::other("fail_at= refuses this one");
            return Err(CloudflareProjectionStoreError::step(refused));
        }
        batch.push(
            "INSERT INTO replay_total (one, amount) VALUES (1, ?1) \
             ON CONFLICT (one) DO UPDATE SET amount = amount + excluded.amount",
            [SqlValue::Integer(event.into_event().0)],
        );
        Ok(())
    }
}

/// Whether a run or a reset of the view is going. The guide's, word for word.
#[derive(Debug, Default)]
pub(super) struct Turn(Cell<bool>);

/// Ends the turn when it is dropped, so a run that fails ends it too.
struct Held<'a>(&'a Turn);

impl Turn {
    /// `None` if somebody else has it.
    fn take(&self) -> Option<Held<'_>> {
        if self.0.replace(true) {
            None
        } else {
            Some(Held(self))
        }
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.0.set(false);
    }
}

/// `seed`, `save`, `run`, `reset` or `total`, over the object `state` belongs to,
/// where `turn` is what an `alone` run or reset takes.
pub(super) async fn run(
    state: &State,
    turn: &Turn,
    route: &str,
    request: &Request,
) -> Result<Response> {
    let url = request.url()?;
    let held = if url.query_pairs().any(|(key, _)| key == "alone") {
        let Some(held) = turn.take() else {
            return Response::ok("busy");
        };
        Some(held)
    } else {
        None
    };
    let done = match route {
        "seed" => match number(&url, "events") {
            Some(Ok(events)) => seed(state, events).await,
            _ => return Response::error("events= is not a count", 400),
        },
        "save" => seed(state, 1).await,
        "run" => {
            let pause_every = number(&url, "pause_every").transpose();
            let fail_at = number(&url, "fail_at").transpose();
            let (Some(Ok(chunk)), Ok(pause_every), Ok(fail_at)) =
                (number(&url, "chunk"), pause_every, fail_at)
            else {
                return Response::error("chunk=, pause_every= or fail_at= is not a count", 400);
            };
            let projection = Total {
                pause_every,
                fail_at,
                ..Total::new()
            };
            replay(state, Chunk::of(chunk), projection).await
        }
        "reset" => reset(state).await,
        "total" => total(state),
        other => return Response::error(format!("no replay route {other}"), 404),
    };
    drop(held);
    match done {
        Ok(answer) => Response::ok(answer),
        Err(fault) => Response::error(fault.to_string(), 500),
    }
}

fn number<N: FromStr>(url: &Url, name: &str) -> Option<core::result::Result<N, N::Err>> {
    url.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.parse())
}

/// Both stores over the object, migrated, and the read model's table.
fn open(
    state: &State,
) -> core::result::Result<(CloudflareEventStore, CloudflareProjectionStore), Fault> {
    let sql = SqlStorage::from_state(state);
    sql.exec(
        "CREATE TABLE IF NOT EXISTS replay_total (one INTEGER PRIMARY KEY, amount INTEGER NOT NULL)",
        &[],
    )?;
    let log = CloudflareEventStore::new(sql);
    log.migrate()?;
    let models = CloudflareProjectionStore::from_object_state(state.as_raw())?;
    models.migrate()?;
    Ok((log, models))
}

async fn seed(state: &State, events: usize) -> core::result::Result<String, Fault> {
    let (log, _) = open(state)?;
    let deposit = Event::new(DEPOSITED, Deposited(1).encode(&Json)?)?;
    let mut left = events;
    while left > 0 {
        let batch = vec![deposit.clone(); left.min(SEED_BATCH)];
        log.append(&batch, None).await?;
        left = left.saturating_sub(SEED_BATCH);
    }
    Ok("saved".to_owned())
}

async fn replay(
    state: &State,
    chunk: Chunk,
    mut projection: Total,
) -> core::result::Result<String, Fault> {
    let (log, models) = open(state)?;
    let source = Source::new(&log, log.store_id()?);
    let done = run_projection(source, &models, &mut projection, &Json, chunk).await?;
    Ok(done.applied.to_string())
}

/// Deletes the rows and the checkpoint the runner keeps, as the guide to
/// rebuilding a read model does.
async fn reset(state: &State) -> core::result::Result<String, Fault> {
    let (_, models) = open(state)?;
    let mut deletes = models.begin().await?;
    deletes.push("DELETE FROM replay_total", []);
    models
        .reset(deletes, &checkpoint_id(&Total::new())?)
        .await?;
    Ok("reset".to_owned())
}

fn total(state: &State) -> core::result::Result<String, Fault> {
    let sql = SqlStorage::from_state(state);
    let mut rows = sql.exec("SELECT amount FROM replay_total", &[])?;
    let Some(row) = rows.next_row() else {
        return Ok("0".to_owned());
    };
    match row?.values() {
        [SqlValue::Integer(amount)] => Ok(amount.to_string()),
        other => Err(format!("not a total: {other:?}").into()),
    }
}
