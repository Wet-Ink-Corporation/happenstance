# Run happenstance in production

> **Answers:** `how-to` — What do I have to set up and watch before real users depend on this?

Your first program works, and now it has to keep working while nobody is
looking at it. This page goes through what an application on happenstance needs
from the people who run it: a loop that keeps its read models current, an order
for deployments, a number for retries, a limit on how much history a decision
reads, a few things to watch, and a copy of the log that you have tried
restoring.

If your log was ever written by `0.8` or older on Postgres or Neon, read *Fixed in
0.9.0* in your store's README first. Concurrent writers could make a read model
miss an event
([#570](https://github.com/Wet-Ink-Corporation/happenstance/issues/570)), and the
upgrade does not bring back what it missed.

## Keep the read models current

A [read model](event-sourcing-and-cqrs.md#cqrs-one-side-decides-the-other-side-answers)
is built by `run_projection`, which applies what is new and returns. Stores do
not announce new events, so something has to call it again. That is your loop:

- **Run exactly one loop per view, in the whole deployment.** Nothing stops a
  second one. Two loops over one view each apply events the other has applied, so
  a view that counts is wrong, and no error says so. If your application runs as
  several copies, start the loop in one of them, or take a lock first. Watch the
  overlap during a rolling deploy too.
- **Wait between passes** that found nothing. The wait is the longest a view
  lags when all is well, so choose it from what your users notice.
- **Separate the failures that pass from the ones that do not.** A store that
  was busy or unreachable is worth another try, after a longer wait. An event
  the projection cannot decode or apply will fail the same way for ever, and
  the view stays at the event before it until somebody acts.
- **Stop between passes.** A pass that is cut off loses only the chunk it was
  on, because the rows and the checkpoint commit together
  ([PS-1](../spec/SPECIFICATION.md#41-status-and-what-would-freeze-the-port)). Stopping between
  passes just saves doing that chunk twice.

The program below is such a loop. Its second half measures how far behind a
view is, which the section on [what to watch](#what-to-watch) uses.

```rust
use std::time::Duration;

use happenstance::{bytes::Bytes, Codec, CodecError, DomainEvent, Event, EventType};
use happenstance::{checkpoint_id, collect, run_projection, Checkpoint, Chunk, Delivered};
use happenstance::{EventStore, Json, MemoryEventStore, MemoryProjectionBatch};
use happenstance::{MemoryProjectionStore, MemoryProjectionStoreError, Projection};
use happenstance::{projection_query, ProjectionError, ProjectionId, ProjectionStore};
use happenstance::{ReadOptions, SequencedEvent, Tags};
use tokio::sync::watch;

type Failure = Box<dyn core::error::Error>;
type Stopped = ProjectionError<
    <MemoryEventStore as EventStore>::Error,
    MemoryProjectionStoreError,
    MemoryProjectionStoreError,
>;

/// The wait after a pass that worked, and the longest wait after one that did not.
const IDLE: Duration = Duration::from_millis(10);
const LONGEST: Duration = Duration::from_secs(30);

/// Whether trying again could help. Listed by what can pass, so that a failure
/// added in a later release stops the loop rather than spinning it.
fn may_pass(err: &Stopped) -> bool {
    matches!(
        err,
        ProjectionError::Read { .. }
            | ProjectionError::Checkpoint(_)
            | ProjectionError::Begin { .. }
            | ProjectionError::Commit { .. }
            | ProjectionError::RecordSource(_)
            | ProjectionError::RecordQuery(_)
    )
}

/// Keeps one view current until `stop` says otherwise, or until it is stuck.
async fn keep_current(
    log: &MemoryEventStore,
    views: &MemoryProjectionStore,
    orders: &mut Orders,
    mut stop: watch::Receiver<bool>,
) -> Result<(), Stopped> {
    let chunk = Chunk::of(core::num::NonZeroUsize::MIN.saturating_add(255));
    let mut wait = IDLE;
    while !*stop.borrow_and_update() {
        match run_projection(log.into(), views, orders, &Json, chunk).await {
            Ok(_) => wait = IDLE,
            Err(err) if may_pass(&err) => wait = LONGEST.min(wait * 2),
            // Tell somebody: this view does not move again by itself.
            Err(err) => return Err(err),
        }
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            changed = stop.changed() => if changed.is_err() { break },
        }
    }
    Ok(())
}

/// The first event this view has still to apply, or `None` if it is current.
async fn first_waiting(
    log: &MemoryEventStore,
    views: &MemoryProjectionStore,
    orders: &Orders,
) -> Result<Option<SequencedEvent>, Failure> {
    // The query the runner reads with. One written by hand can leave a type out.
    let query = projection_query(orders)?;
    let mut options = ReadOptions::new().limit(1);
    if let Checkpoint::Live { through } = views.checkpoint(&checkpoint_id(orders)?).await? {
        // `from` includes the position it is given, so start at the next one.
        let Some(next) = through.next() else { return Ok(None) };
        options = options.from(next);
    }
    Ok(collect(log.read(&query, options)).await?.into_iter().next())
}

#[tokio::main]
async fn main() -> Result<(), Failure> {
    let log = MemoryEventStore::new();
    let views = MemoryProjectionStore::new();
    let mut orders = Orders { id: ProjectionId::new("orders")?, scope: Tags::empty() };
    let placed = OrderPlaced { order: "o-1".into() };
    log.append(&[Event::new("OrderPlaced", Json.encode(&placed)?)?], None).await?;

    let behind = first_waiting(&log, &views, &orders).await?;
    assert!(behind.is_some_and(|event| event.recorded_at.as_millis() > 0));

    // Run the loop until the view is current, then ask it to stop.
    let (stop, stopping) = watch::channel(false);
    let watcher = Orders { id: orders.id.clone(), scope: orders.scope.clone() };
    let (ran, asked) = tokio::join!(
        keep_current(&log, &views, &mut orders, stopping),
        async {
            while first_waiting(&log, &views, &watcher).await?.is_some() {
                tokio::time::sleep(IDLE).await;
            }
            stop.send(true)?;
            Ok::<_, Failure>(())
        },
    );
    ran?;
    asked?;
    assert_eq!(views.get("o-1"), Some(1));

    // An event nobody can read stops the view, and the error says where.
    let broken = log.append(&[Event::new("OrderPlaced", &b"not json"[..])?], None).await?;
    let (_stop, stopping) = watch::channel(false);
    let stuck = keep_current(&log, &views, &mut orders, stopping).await;
    let Err(stuck) = stuck else { return Err("it should have stopped".into()) };
    assert_eq!(stuck.position(), Some(broken));
    Ok(())
}

// The view: one row per order.
# #[derive(serde::Serialize, serde::Deserialize)]
# struct OrderPlaced { order: String }
# const ORDER_PLACED: EventType = EventType::from_static("OrderPlaced");
# impl DomainEvent for OrderPlaced {
#     const EVENT_TYPES: &'static [EventType] = &[ORDER_PLACED];
#     fn event_type(&self) -> EventType { ORDER_PLACED }
#     fn tags(&self) -> Tags { Tags::empty() }
#     fn encode<C: Codec>(&self, codec: &C) -> Result<Bytes, CodecError> { codec.encode(self) }
#     fn decode<C: Codec>(codec: &C, _: &EventType, data: &Bytes) -> Result<Self, CodecError> {
#         codec.decode(data)
#     }
# }
# struct Orders { id: ProjectionId, scope: Tags }
# impl Projection for Orders {
#     type Event = OrderPlaced;
#     type Store = MemoryProjectionStore;
#     type Error = MemoryProjectionStoreError;
#     fn id(&self) -> &ProjectionId { &self.id }
#     fn scope(&self) -> &Tags { &self.scope }
#     async fn apply(
#         &mut self,
#         event: Delivered<OrderPlaced>,
#         batch: &mut MemoryProjectionBatch,
#     ) -> Result<(), MemoryProjectionStoreError> {
#         batch.write(event.into_event().order, 1);
#         Ok(())
#     }
# }
```

A view that is stuck needs a decision from you. Fix the code that could not
read the event and deploy it, and the view carries on from where it stopped. Or
override [`Projection::on_error`](https://docs.rs/happenstance/latest/happenstance/trait.Projection.html)
to record the event and skip it, if a view with a known hole is better than one
that has stopped. Your other views carry on meanwhile, because each has its own
checkpoint. The
[rebuilding example](../examples/rebuilding-read-models/src/main.rs) shows a
stuck view beside one that is not.

## Migrate, then deploy

A new release may need a column or a table that the last one did not. The order
is the same each time: apply the new schema, then start the new build. A build
that starts first fails on its first write, with the database's own error.

| Store | What applies the schema |
| --- | --- |
| SQLite | Opening the file. There is nothing to run |
| Postgres | `migration::apply(&pool)`, and `migration::apply_projection(&pool)` for views |
| Neon | Each migration sent with `migration::request`, in the order its README gives |
| Durable Object | Building the store in the object |

Applying a schema that is already there changes nothing. Take a
[backup](#keep-a-copy-of-the-log) first all the same, and read the release's
[changelog](../CHANGELOG.md) and its upgrade guide: that is where a release says
whether the build before it can go on writing meanwhile.

**Check whether the deploy changes a view.** Adding an event type to a
projection, or a scope, changes its query. The first run of that build then
stops with `ProjectionError::QueryChanged` and applies nothing, because its rows
came from the old query. Decide before you deploy which to do, because a rolling
deploy runs both builds at once:

- **Clear the view and let it start again.** Stop the old build's runner first,
  then clear, then start the new one. Rolling back needs the view cleared again.
- **Give it a new name** and empty rows of its own, and build it beside the old
  one. Both builds can then run together.

[Rebuild a read model](rebuild-a-read-model.md#when-the-query-changes) shows both.

## Choose how often a command tries again

`commit` tries again when another writer got in first, and when the store was
too busy to take the write. You choose how many times.

- **Start with five**, and count how often a command uses more than one.
  `Committed::attempts` tells you.
- **Attempts follow one another at once.** `commit` does not wait between them,
  so when they run out because the store stayed busy, wait before you send the
  command again. Add some randomness to that wait, or every client comes back
  together.
- **Know how long one attempt can take.** SQLite waits up to fifteen seconds
  for its write lock before it answers *busy*, so five attempts can take more
  than a minute. Put your own timeout around the request, above that, and treat
  one that fires as *I do not know whether it was written*.

[Retry a command](retry-a-command.md) has the program, and says what makes the
last case safe.

## Keep the history a decision reads short

A decision reads every event its query matches, each time it runs. That read is
what grows as the log gets older. The append does not: its condition looks only
at what arrived since the read.

Measured on a Durable Object store, in Cloudflare's local runtime, one tag's
events read in full and then one event appended:

| Matching events | Read | Storage rows read | Append |
| --- | --- | --- | --- |
| 1,000 | 14 ms | 4,002 | 5 ms |
| 20,000 | 178 ms | 80,002 | 5 ms |

That is about 9 µs and four rows an event, and Cloudflare bills by the row. Your
own fold comes on top. Other stores will give other numbers, so measure yours;
the shape is the same.

- **Up to about a thousand events, do nothing.** Few rules match more than a few
  hundred.
- **Past that, narrow the boundary first.** Look for event types the decision
  reads and never uses, and for a tag that names more than the rule is about. A
  limit per day needs that day's events, so give them a tag for the day.
  [What is DCB?](what-is-dcb.md#each-decision-chooses-its-own-boundary) says how
  a decision chooses. Leave out only what cannot change the answer: the
  condition protects what the query covers and nothing else.
- **When the rule really needs all of it, keep the answer in a table.** An
  account with no closing date has a balance made of every movement. On a
  Durable Object, write the balance in the same transaction as the event, and
  the decision reads one row that is never behind.
  [Commit events together with your own rows](run-on-a-durable-object.md#commit-events-together-with-your-own-rows)
  shows how. Every command that changes the balance has to go through that
  transaction.

The other stores have no call that writes your row in the append's transaction.
Do not decide from a read model there instead: it follows the log, so it can be
behind when you read it. Close the period, as accounts do. Append an event that
carries the balance forward, and have later decisions read from it, under a tag
for the new period. Give the closing event a condition over the old period, and
have every movement's condition cover the event that closes its period, so that
nothing is added to a period after it has been counted.

happenstance does not save a fold's state for you. The measurements, and why not,
are in [#569](https://github.com/Wet-Ink-Corporation/happenstance/issues/569).

## What to watch

Everything in this table is a value happenstance hands you, to record with
whatever you use already. It writes no metrics.

| Watch | Where it comes from | What it means |
| --- | --- | --- |
| How long the oldest waiting event has waited, per view | `first_waiting` above, and `recorded_at` | The view's lag. Alert on this one |
| A view that stopped | The error from the loop, and its `position()` | A person has to act |
| Skipped events | `Progressed::skipped` | Holes in the view, if your `on_error` skips |
| Attempts per command | `Committed::attempts` | Rising means commands compete for the same rule |
| Commands that ran out | `CommandError::Exhausted`, split by `is_busy()` | A busy store, or one rule everybody wants at once |

Measure lag in time. The difference between two positions does not count events,
because stores may leave gaps, and a view's checkpoint stops at the last event it
is interested in, which can be far below the newest one.

`recorded_at` comes from the clock of whichever store wrote the event, so an
event that was synced from a device carries the device's time.

Each store has one thing of its own to watch:

- **Postgres and Neon:** the longest open write transaction anywhere on the
  server. Reads stop below it, so one forgotten `BEGIN` in another application
  holds back every view.
- **SQLite:** free disk space, and the size of the `-wal` file. A reader that
  stays open for a long time keeps that file from shrinking.
- **Durable Object:** rows read and written per request, which is what you pay
  for.

### See inside a command or a rebuild

Turn on the `tracing` feature of `happenstance`, and it reports what it is doing
to the [`tracing`](https://docs.rs/tracing) subscriber your application installs.
The feature is off by default, and without it nothing is linked.

| Name | Level | Fields |
| --- | --- | --- |
| span `commit` | debug | `attempts`, `position` |
| span `append`, in `commit` | debug | `attempt`, `events` |
| event *append refused, deciding again* | debug | `attempt`, `busy` |
| span `run_projection` | info | `views` |
| span `chunk`, in `run_projection` | info | `projection` |
| event *chunk committed* | info | `projection`, `through`, `applied`, `skipped` |

*Chunk committed* is the line to look for during a rebuild. It comes once a chunk,
and says which view it is and how far its rows go.

`attempts` is recorded when a command answers, whatever the answer. A command that
your own timeout stops never answers, so count its `append` spans instead.

No field holds a payload, a tag, metadata or an error's text, any of which may be
personal data. `projection` is the name you gave the view, so keep people out of
that name. Read these names, and do not build on them: a minor release may change
them.

## Choose an encoding

`commit` stores events as JSON. Keep it unless you have measured a reason not to:
a person can read it, and any tool can too. `Postcard` and `Cbor` are smaller,
and each is a feature you turn on.

- **You can change later.** Every event says how it was encoded, so one log can
  hold several encodings, and a build reads each one whose feature is on. Turn
  the new feature on everywhere before anything writes with it.
- **Postcard stores no field names.** Adding, removing or reordering a field
  makes older events unreadable or, worse, readable as something else. Add a new
  event type instead.
- **Never rename an event type or drop it from `EVENT_TYPES`** while the log
  holds one. The events stay, and every decision and view stops seeing them.

[The telemetry example](../examples/telemetry-across-codecs/src/main.rs) changes
both the encoding and the shape of an event in one log.

## Keep a copy of the log

The log is the only thing you cannot rebuild. Views can be made again from it, so
back up the log first and the views only to save time.

Use the database's own tool where it has one:

- **SQLite:** `VACUUM INTO` or the backup API. Do not copy the file while
  something has it open: the newest events may still be in the `-wal` file
  beside it.
- **Postgres:** `pg_dump`, or point-in-time recovery.
- **Neon:** a branch, or its point-in-time restore.
- **Durable Object:** the platform's point-in-time bookmarks, which reach back a
  limited time. [Its page](run-on-a-durable-object.md#restore-the-object-to-an-earlier-point)
  has the steps.

happenstance also has an export of its own, in `happenstance-sync` behind the
`backup` feature. It writes the log to files and restores a new store from them,
and it is the way to keep a copy of a Durable Object outside Cloudflare. Restore
into the same kind of store. Another kind works only if every write in the log
fits its limits, and Neon's are the smallest. A store restored that way needs no
re-mint. The Durable Object page has
[the routine](run-on-a-durable-object.md#keep-a-copy-of-the-log-outside-the-object).

**After a restore by the database's own tool, call `remint_identity` before the
first append.** A restored store does not know that it is a copy. It would hand
out identities that already belong to events written after the backup, and a
store it syncs with would then drop the new events as ones it has seen, with no
error. Each store's README has the procedure.

A view whose checkpoint is ahead of a restored log is also wrong, and it stays
quiet about it. Restore the views from the same moment as the log, or rebuild
them. After the re-mint, each view stops with `ProjectionError::SourceChanged`
until you have said which of the two you did:
[rebuild a read model](rebuild-a-read-model.md#re-pointing-a-view-at-another-store)
covers both.

Try a restore before you need one. Restore into an empty database, re-mint it,
rebuild one view, and compare it with the live one.

## Before you go live

- [ ] Your store's README is read, including what it costs a caller.
- [ ] Every view has exactly one loop, and somebody is told when one stops.
- [ ] Lag is measured in time, with an alert.
- [ ] Commands have a retry bound, a timeout and a request id.
- [ ] The deploy applies the schema before the new build starts.
- [ ] A backup has been restored once, by the person who would have to do it.
- [ ] You have read [what happenstance leaves to you](what-is-left-out.md).
