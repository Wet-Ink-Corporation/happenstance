# Run on a Durable Object

> **Answers:** `how-to` — How do I run the event store inside a Cloudflare Durable Object?

This page is for you if you build on Cloudflare Workers and want your event log
to live inside a Durable Object. By the end you will have a store built inside
your object's class, decision code that runs there unchanged from your host
tests, and a clear picture of what the store refuses and what has not yet been
proven about it.

Why a Durable Object? Each object is a single-threaded actor that owns its own
SQL storage. Its code never runs on two threads at once, so no two writes can
race at the storage level, which makes it a natural home for a log. It is
*re-entrant*, though: while one request is waiting at an `.await`, another can
start, so a decision still guards its write with a condition. The store from
[`happenstance-cloudflare`](../crates/happenstance-cloudflare/README.md),
`CloudflareEventStore`, writes the log to that storage, compiled for
`wasm32-unknown-unknown`.

If you have not yet decided that a Durable Object is where your log belongs,
[choose a store](choose-a-store.md) compares it with the other four stores first.

Everything below comes from the crate's README, its crate-root documentation, or
the documentation of the item named. Where a name appears *in italics*, it is a
section heading in one of those, so you can read more there.

## Build the store in the object

A `#[durable_object]` class is constructed with a `worker::State`. You build the
store from that state, and create its tables before the first append. Three
steps:

- **Construct.** Call
  `CloudflareEventStore::new(SqlStorage::from_state(&state))`.
  `SqlStorage::from_state` is shorthand for
  `SqlStorage::new(state.storage().sql())`, the spelling in the README's *Use*
  section. The store never creates storage of its own: both of its
  constructors, this one and `namespaced` below, take the object's storage as
  an argument.
- **Migrate.** Call `migrate()`. It creates the schema with
  `CREATE … IF NOT EXISTS` throughout, so it is safe to call every time the
  object starts. Its first run also mints this object's `StoreId` and keeps it
  in the object's own tables, where every later handle reads it back. It is
  synchronous, and returns a `CloudflareEventStoreError` if a statement fails.
- **Use it.** From here the store takes the same calls as any other store:
  `read_decision_model`, then `append` under an `AppendCondition`. The README's
  *Use* section shows a whole enrolment decision written that way.

The README's example is compiled by the crate's tests but marked `no_run`. Off
the Workers target, every `worker` binding is a stub that panics, so the code can
be type-checked on a laptop but only runs inside an object.

Cloning the store gives you a second handle onto the same log, not a copy of it,
because cloning a `SqlStorage` points at the same storage.

### A working class to read

The repository's test harness for this crate contains a real class, split over
two files. It is never published, so read it for its shape and ignore its
request routing:

- [Its object](../harness/workerd/src/object.rs) is the class: a struct holding
  the `State` it was constructed with, and a `fetch` that handles each request.
- [Its fixture](../harness/workerd/src/fixture.rs) is where a store is built:
  `SqlStorage::from_state(state)`, then `CloudflareEventStore::namespaced`, then
  `migrate()`. It uses `namespaced` rather than `new` because it keeps several
  logs in one object, which the next section explains.

## Keep several logs in one object

By default, one object holds one log. That is often what you want, but sometimes
you want several separate logs in the same object, for example one per tenant.

To do that, build each store with
`CloudflareEventStore::namespaced(sql, &namespace)`, where `namespace` is a
`TableNamespace`. Each namespace keeps its log in its own tables. Two namespaces
share no rows, no position sequence and no incarnation (the per-log identity
every `EventId` carries), so an `EventId` written in one is never found in
another. Two handles built under the same namespace are two handles
onto one log.

`migrate()` runs per namespace, so call it on each store before its first
append. `CloudflareEventStore::namespaced`'s own documentation carries a
compiled example.

The namespace becomes part of a SQL table name. Rather than trying to quote it
safely, `TableNamespace::new` only accepts names that are already safe:

- lowercase ASCII letters, digits and `_`;
- starting with a letter, and not beginning with `sqlite`;
- at most `TableNamespace::MAX_LEN` bytes, which is 64.

A name that breaks a rule comes back as an `InvalidTableNamespace` that names
the first rule it broke.

## Keep the store on the object's turn

This is the one part of the page that is specific to Rust, and it is worth
understanding before you write any code.

**What `Send` means.** In Rust, a type is `Send` if it is safe to move to
another thread. The compiler works this out for you and refuses, at compile
time, any code that would move a non-`Send` value across threads. Most types
are `Send`. A type that is not is written `!Send`.

**Why this store is `!Send`.** Inside Workers, the crate holds every JavaScript
value behind an `Rc`, a reference-counted pointer that is cheap because it does
no thread synchronisation. That same fact makes `Rc` `!Send`, whatever it holds,
and so `CloudflareEventStore` is `!Send` and `!Sync` too. Its error type is
`!Send` as well, which the contract allows
([ES-6](../spec/SPECIFICATION.md#es-6--error-carries-no-send-or-sync-bound-and-the-strength-is-a-marker)).

**Why there are two traits.** happenstance derives two flavours of the store
contract from one definition. `EventStore`, the bare flavour, asks for no
`Send`. `SendEventStore` also promises that the store and its futures are `Send`,
so a multi-threaded runtime can take them. Every `SendEventStore` is also an
`EventStore`, but not the other way round.

`CloudflareEventStore` can only implement the bare `EventStore`.

### Write decision code against `EventStore`

Write your decision functions generic over `EventStore`, the weaker of the two
([ES-1](../spec/SPECIFICATION.md#es-1--one-definition-two-flavours-and-generic-code-binds-the-weaker-one)).
Then one function runs in the object and, unchanged, against the in-memory store
in a host test. You test your rules on your laptop, and deploy the same code.

The program below shows this. This page's examples cannot depend on the
Cloudflare crate, so it uses a stand-in, `ObjectLocal`, with the same shape as
`CloudflareEventStore`: its storage sits behind an `Rc`, and it implements only
the bare flavour.

```rust
use std::rc::Rc;

use happenstance::futures_core::Stream;
use happenstance::{AppendCondition, AppendError, Event, EventId, EventStore};
use happenstance::{MemoryEventStore, Query, QueryItem, ReadOptions, SequencePosition};
use happenstance::{SequencedEvent, Tags, read_decision_model};

type Failure = Box<dyn core::error::Error>;

/// A stand-in with the Durable Object store's shape: its storage sits behind
/// an `Rc`, so it is `!Send`, and it implements only the bare flavour.
#[derive(Clone)]
struct ObjectLocal(Rc<MemoryEventStore>);

impl EventStore for ObjectLocal {
    type Error = <MemoryEventStore as EventStore>::Error;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> {
        self.0.read(query, options)
    }

    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        self.0.append(events, condition).await
    }

    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        self.0.head().await
    }

    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        self.0.contains_event_id(id).await
    }
}

/// Takes a seat on a course of two. Bound on the bare flavour, so it takes
/// the object's store and the memory store alike.
async fn enrol<S: EventStore>(store: &S, student: &str) -> Result<bool, Failure> {
    let course = Tags::from_pairs([("course", "c1")])?;
    let seats = Query::from_item(QueryItem::new(["StudentEnrolled"], course.clone())?);
    let (taken, last_seen) = read_decision_model(store, &seats).await?;
    if taken.len() >= 2 {
        return Ok(false);
    }
    let seat = Event::new("StudentEnrolled", student.as_bytes().to_vec())?.with_tags(course);
    let guard = AppendCondition::new(seats.clone()).after_every_guard_opt(last_seen);
    store.append(&[seat], Some(&guard)).await?;
    Ok(true)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Failure> {
    let object = ObjectLocal(Rc::new(MemoryEventStore::new()));
    let alias = object.clone();
    assert!(enrol(&object, "s1").await?);
    assert!(enrol(&alias, "s2").await?);
    // The clone is a second handle onto the same log, so the course is full.
    assert!(!enrol(&object, "s3").await?);

    // The same function, unchanged, against the memory store.
    let host = MemoryEventStore::new();
    assert!(enrol(&host, "s1").await?);
    Ok(())
}
```

In your object, you pass your `CloudflareEventStore` to `enrol` in the same
place. Await it in the handler that received the request, on the object's own
turn.

### Do not hand the store to anything that needs `Send`

Anything that might move work to another thread will refuse the store. A
`SendEventStore` bound refuses it, and so does `tokio::spawn`, which may run the
task on a different thread. This is the compiler protecting you, not a
limitation to work around.

The program below captures an `Rc` handle in a spawned task. The compiler
refuses it with *future cannot be sent between threads safely*, because the
captured `Rc<MemoryEventStore>` is not `Send`:

```rust,compile_fail
use std::rc::Rc;

use happenstance::{EventStore, MemoryEventStore, Query, ReadOptions, collect};

/// Counts the events in the log. Bound on the bare flavour.
async fn count<S: EventStore>(store: &S) -> Result<usize, S::Error> {
    Ok(collect(store.read(&Query::all(), ReadOptions::new())).await?.len())
}

#[tokio::main]
async fn main() {
    let object = Rc::new(MemoryEventStore::new());
    let task = tokio::spawn(async move { count(&*object).await });
    assert!(matches!(task.await, Ok(Ok(0))));
}
```

A `compile_fail` example passes however it fails to compile, so on its own it
would also pass if it failed for some unrelated reason. The control below is the
same program with the handle behind an `Arc`, the thread-safe counterpart of
`Rc`. It compiles and runs, which shows the `Rc` was the only problem:

```rust
use std::sync::Arc;

use happenstance::{EventStore, MemoryEventStore, Query, ReadOptions, collect};

/// Counts the events in the log. Bound on the bare flavour.
async fn count<S: EventStore>(store: &S) -> Result<usize, S::Error> {
    Ok(collect(store.read(&Query::all(), ReadOptions::new())).await?.len())
}

#[tokio::main]
async fn main() {
    let object = Arc::new(MemoryEventStore::new());
    let task = tokio::spawn(async move { count(&*object).await });
    assert!(matches!(task.await, Ok(Ok(0))));
}
```

### What staying on one turn costs you

Nothing. A Durable Object's code runs on one thread and owns its storage, so
there is no second thread to race against. Requests can still interleave at
`.await` points, which is why your decision keeps its condition. But `append`
itself awaits nothing between checking the condition and writing the batch, so
no other request can slip in there, and it never reports `AppendError::Busy`. `CloudflareEventStoreError`'s documentation
explains this under *Why this store never reports `AppendError::Busy`*.

For the same reason, the conformance suite's concurrency tests, which race
several threads against one store, are not run against this store. The crate
root explains why under *The concurrency family is not invoked, and that is a
reason rather than a silence*.

## Know what the store refuses

Every store has limits. Knowing these before you deploy saves you from
discovering them in production.

### Capacity

The store checks each batch against five ceilings before it sends any SQL. A
batch over one is refused as `AppendError::ExceedsStoreLimit`, naming the
`StoreLimit` it crossed, so you can tell a capacity refusal apart from a storage
failure
([VT-25](../spec/SPECIFICATION.md#vt-25--a-capacity-refusal-is-distinguishable-from-a-store-failure)).
The README states the ceilings under *The limits this store declares*:

| Limit | Declared |
| --- | --- |
| payload (`data`) | 1,048,576 bytes (1 MiB) |
| tags per event | 1,024 |
| events per append | 1,024 |
| `metadata` per event | 524,288 bytes (512 KiB) |
| tags per call, summed over its events | 262,144 |

The first four numbers are the store's chosen policy, not a measured physical limit. They
were set when Cloudflare documented a row limit of 2 MB, and an event at all four
ceilings at once fits in that. Cloudflare has since raised its limit to 8 MB. The
store's ceilings have not changed. Metadata over its ceiling is refused as `StoreLimit::MetadataLen`. That
limit has no guaranteed minimum, so another store may accept less metadata. The
crate publishes no constants for them, so copy the numbers from the README rather
than naming them in code.

The fifth was measured. A deployed object reset on one call of 512 events of
1,024 tags each, so the store refuses a call carrying more than 262,144 tags in
all, as `StoreLimit::TagsPerBatch`, half that wall
([VT-36](../spec/SPECIFICATION.md#vt-36--min_supported_tags_per_batch-is-a-floor-of-8192)).
An `ingest` call counts its compensation too. A sync runner splits a call
refused this way, because the call is too big and its events are not.

### Storage per event

One object holds at most 10 GB, so it helps to know what an event takes. Beyond
its own `data` and `metadata`, an event with two tags takes about 230 to 390
bytes: its columns, two indexes, and one row for each tag. Short tags are at the
low end, and tags carrying a 128-bit id at the high end, because each tag is
stored twice.

An event of 113 bytes comes to about 350 bytes with short tags and 470 with
long ones, which is over 20 million events in one object. The
[measurement](../experiments/durable-object-footprint/README.md) splits this by
table, and says why the schema keeps each repetition. For an exact figure, read
your own object's `ctx.storage.sql.databaseSize`.

### Query width

A wide query is not refused, but it may cost several statements. `workerd` caps
one SQL statement at 5 compound `SELECT` terms, 100 bound parameters and 100,000
bytes. To stay inside those caps, the store splits a wide query across several
statements and merges the results.

The two widths it splits at are public:
`CloudflareEventStore::MAX_QUERY_ARMS_PER_STATEMENT`, which is 5, and
`CloudflareEventStore::MAX_QUERY_PARAMETERS_PER_STATEMENT`, which is 90. A
128-item query takes 26 statements here, and every store must accept at least
that many items
([VT-23](../spec/SPECIFICATION.md#vt-23--min_supported_query_items-is-a-floor-of-128)).

To see what a decision's query will cost before you deploy it, call
`CloudflareEventStore::planned_statement_count(&query)`. It counts the
statements it takes to ask the query once, which is what an append guard does. A
page of a read does the same, but asks again when one of several items matches
rarely (the crate root, *The query widths this store does not refuse*).

### Positions

Workers SQL hands integers back through a JavaScript number, which can only
hold whole numbers exactly up to 2^53 − 1. A stored position past that bound is
reported as `CloudflareEventStoreError::StoredPosition` rather than silently
rounded.

### A failed batch

A batch of events must land whole or not at all
([ES-18](../spec/SPECIFICATION.md#es-18--atomicity)). On a Durable Object, the
platform's own commit does not give you that here. The object's turn commits
when the handler returns normally, and the store turns every failure into an
`Err` and returns normally, so the turn would happily commit a half-written
batch.

So the store makes the batch all-or-nothing itself. A batch's rows only become
events at its last statement, which stamps every row with its event identity at
once. If the batch fails before that stamp, its rows are invisible to every
read. The store then sweeps those rows away, but that sweep is tidying up, not
what makes the batch safe (the `event_store` module, *Why the whole object is
one consistency boundary*).

If the sweep itself fails, `append` reports
`CloudflareEventStoreError::PartialBatch`. Despite the name, the batch did not
land, and that variant's own documentation says a retry is safe. Older wording
in the crate root says the opposite; that is tracked in
[issue #257](https://github.com/Wet-Ink-Corporation/happenstance/issues/257).

### A dropped append

In async Rust, dropping a future before it finishes normally cancels the work.
The contract leaves open what a dropped `append` does, and asks each store to
say
([ES-23](../spec/SPECIFICATION.md#es-23--cancellation-outcome-is-unspecified-and-that-is-the-contract)).

This store's answer is simple: `append` contains no `.await`, so it has run to
completion by the time it is first polled, and dropping it cannot cancel it.
Code written generic over `EventStore` should not rely on that, because other
stores answer differently (the `event_store` module, *Cancellation*).

### Commit events together with your own rows

You may keep tables of your own beside the log, such as an account's current
balance. An event and the row it changes should land together or not at all.

Cloudflare's `transactionSync` gives you that, but its callback is synchronous, so
it cannot await `append`. Call `append_sync` inside it instead. It is the same
append, with the same condition and the same errors, as a plain function. Its
documentation has a whole deposit written that way, compiled by the crate's
tests, including how to keep "the condition was violated" apart from "the
storage failed" when `worker` fixes the callback's error type.

Three things to know:

- **An error the callback returns removes the events too**, and the store works
  as before.
- **The position is not final until the transaction commits.** A rollback gives
  it back, and the next append hands it to a different event. Return it from the
  callback, and send or log it only afterwards.
- **An error you ignore does not roll back.** If `append_sync` fails and the
  callback still returns `Ok`, your rows commit without the events.

Do not bridge the gap by spawning `append` from inside the callback. The task
runs after the callback has returned, so the event lands outside the transaction
and survives a rollback. [`harness/workerd`](../harness/workerd/README.md) runs
that mistake beside `append_sync` and rejects it.

## Restore the object to an earlier point

Cloudflare lets you roll a Durable Object's storage back to a bookmark: take one
with `getBookmarkForTime` or `getCurrentBookmark`, then call
`onNextSessionRestoreBookmark(bookmark)` and restart the object with
`ctx.abort()`. The restore rolls back everything the store keeps, including the
row that holds its `StoreId` and the counter that hands out positions.

That combination is a hazard. The restored object hands out positions it already
gave to events written after the bookmark, under the same `StoreId`, so it issues
`EventId`s that already name other events. A replication peer that saw the
originals drops the new events as duplicates, and nothing reports an error. The
crate's tests simulate the restore both ways: a peer never receives the next event
if the step below is missed, and receives it if the step is taken.

So after a restore, and before the object accepts its first append, call
`remint_identity` on every log in the object: the store `new` builds, and one
for each `TableNamespace` you use. It returns the new `StoreId`, which is worth
logging.

The object cannot tell it was restored. The platform sends no signal, and
anything the store could write to remember is rolled back too. So whatever
performed the restore has to make this call, and has to keep appends away until
it has. Events from before the bookmark keep their identities, and a re-mint
when no restore happened does no harm: it only starts a new origin. The
procedure is in the
[crate README](../crates/happenstance-cloudflare/README.md), *After a
point-in-time restore*.

## Keep a copy of the log outside the object

A bookmark reaches back a limited time, and it lives and dies with the object.
For a copy you own, export the log to files and put them in R2 or anywhere else
that keeps bytes. The code is `happenstance-sync`'s `backup` module, which reads
through `CloudflareIngestStore`:

```toml
happenstance-cloudflare = { version = "1.0.0-rc.1", features = ["sync"] }
happenstance-sync = { version = "1.0.0-rc.1", features = ["backup"] }
```

The `backup` feature came after 0.9.0, so it needs a later release than that one.
The [module's documentation](../crates/happenstance-sync/src/backup.rs) has the
whole round trip as a compiled program. The routine is:

1. **Once a week, write a full file** with `Export::full`. It hands you the file
   in chunks, so neither the log nor the file has to fit in memory. It ends by
   giving you a `BackupEnd`: 56 bytes that say where the file stopped. Keep them
   in the object's own storage, and only once the upload has finished.
2. **Every night, write what is new** with `Export::following` and the last
   `BackupEnd`, then keep the new one. A failed night costs nothing. The next
   one starts from the last file that finished.
3. **Now and then, restore into a spare object** and run `Restore::comparing`
   against it. A backup nobody has restored is a guess.

Appends made while an export runs are in this file or in the next one, never
lost between them. An export lives in memory, so if the object is evicted
halfway, write that file again. For a long log, `Export::stop` ends a file early
on purpose: write one file per alarm, each following the last.

**Sleep between chunks if the object is in use.** The object's SQL answers at
once, so an export never waits, and while it runs the object does nothing else.
Every other request queues until the export ends, or until your code waits for
something, such as an upload. After each chunk, wait on a timer:
`worker::Delay::from(Duration::from_millis(1)).await`. A future that only wakes
itself is not enough, because it runs again before any request does.

On one machine, under local `workerd`, a full export of 232,000 small events
took 1.7 seconds, and a save sent just after it began waited for all of it. With
a 1 ms sleep after each chunk the export took 3.5 seconds, and the slowest of
635 saves took 9 ms. A chunk is one page of 256 events, unless you change it with
`Export::with_page`. A page of large events takes longer, so ask for fewer of
them.

`Restore` behaves the same way. That matters when you run `Restore::comparing`
against the live object: feed it in small pieces, and sleep between them.

### Restore from the files

Restore into a **new** object:

1. Read each file through a `BackupCheck`. A file that was cut short, or has a
   changed byte, is refused here, before anything is written.
2. Give the results to `Chain::new`, oldest first. It refuses a list with a file
   missing, repeated or out of order.
3. Feed the same files to `Restore::new`. If it is interrupted, run it again
   from the first file: it compares what is already there and carries on.
4. Rebuild your read models from the start. Positions can differ in the new
   object, so an old checkpoint means nothing there.

**Raise the CPU limit for a large log.** A request to an object gets 30 seconds of
CPU unless you ask for more. On a deployed object, a restore of 234,000 small
events ran out after 167,000 of them, and Cloudflare reset the object. Started
again, it carried on and finished, and every event was there. Don't count on
that for a longer log: each start compares what has already landed before it
writes, so at some length it runs out before it writes anything. Set `cpu_ms`
under `[limits]` in `wrangler.toml` for the Worker that restores. The most is
300,000, which is five minutes. `wrangler dev` doesn't apply the limit, so a local
restore won't show you this. An object that was reset has also forgotten the
files it checked, so check them again.

Every event keeps its identity, its time and its place in the order. The new
object has a `StoreId` of its own, so it needs **no** `remint_identity`.

Four things to know:

- **Restore into another Durable Object, not another database**, unless you have
  tried it. A write is restored whole, and this store takes larger ones than the
  others do. One that is over the target's limits stops the restore part way.
- **Check that the target is empty.** A store that holds other events is
  refused. One that already holds the whole backup and more is not: nothing is
  written, and `store_goes_on` in the answer is `true`.
- **A bookmark restore ends the chain.** After you roll an object back and
  re-mint it, `Export::following` refuses the old `BackupEnd`. Start again with
  `Export::full`. If you forget the re-mint, nothing can tell, and the next
  nightly file can leave events out without an error.
- **Old files keep erased data.** An event you delete from the log is still in
  every file made before that. Give the files a lifetime, and make a new full
  file after an erasure.

## Keep the read model somewhere it can commit

A read model, or projection, is a view you build from the log, such as a table
of course capacities. Keep it in the object, beside the log, with
`CloudflareProjectionStore`. It is behind the crate's `projection-store` feature:

```toml
happenstance-cloudflare = { version = "1.0.0-rc.1", features = ["projection-store"] }
```

It came after 0.9.0 too, so it needs a later release than that one.

Build it with `from_object_state(state.as_raw())` and call its `migrate` where you
call the event store's. You create the read model's own tables. Then hand the
store to `run_projection`, as [Rebuild a read model](rebuild-a-read-model.md) does
with another store. The rows and the checkpoint commit in one `transactionSync`,
so an object that is evicted part way never holds one without the other.

In `apply`, queue each statement with `batch.push`. Nothing runs until the commit,
so `apply` cannot ask the batch what it wrote earlier. When a row depends on the
row before it, queue a closure with `batch.push_step`. The closure runs inside the
commit, after everything queued before it, and reads and writes through the
object's SQL. Most running totals do not need one:
`ON CONFLICT … DO UPDATE SET amount = amount + excluded.amount` is enough.

A failing `push_step` closure fails the commit, after `apply` has returned. The
runner does not offer it to the projection's `on_error`, so a projection that skips
events it cannot use still stops there, on every run. Refuse what you can in
`apply`, and put the event's position in the closure's own error.

### Pause during a long replay

`run_projection` goes on until the view has caught up, and nothing in the object
makes it wait. So a replay of a long log is one turn of the event loop, and every
other request queues until it ends. `run_fan_out` is the same. If the object is in
use, sleep in `apply` every few hundred events, before you queue anything:

```text
self.seen += 1;
if self.seen % 500 == 0 {
    worker::Delay::from(Duration::from_millis(1)).await;
}
```

A future that only wakes itself is not enough, because it runs again before any
request does. In a fan-out one view's sleep pauses the whole run, so only the view
that takes the most events has to sleep.

On one machine, under local `workerd`, a replay of 100,000 small events took up to
0.9 seconds, and a save sent just after it began waited for all of it. With a 1 ms
sleep every 500 events the replay took up to 1.6 seconds. The median save sent
meanwhile took 16 ms and the slowest 32 ms. With nothing else going on they took
8 ms and 20 ms. If your `apply` does more work for each event, sleep more often.

**Once `apply` sleeps, give each view one turn at a time.** A sleep that lets a
save in lets in everything else too, and two things can then go wrong with no
error:

- **A second run of the same view** starts from the same checkpoint and applies
  the same events. Every total doubles.
- **A reset of the view** deletes its rows, and the run that was asleep then
  commits the rest. The view is missing the rows from before the reset, and its
  checkpoint says that it is complete.

So keep a flag for each view in the object. Take it before a run and before a
reset, and hold it until they end. A fan-out takes the flag of every view it
runs:

```rust
use std::cell::Cell;

/// Whether a run or a reset of one view is going. A field of the object.
#[derive(Default)]
struct Turn(Cell<bool>);

/// Ends the turn when it is dropped, so a run that fails ends it too.
struct Held<'a>(&'a Turn);

impl Turn {
    /// `None` if somebody else has it.
    fn take(&self) -> Option<Held<'_>> {
        if self.0.replace(true) { None } else { Some(Held(self)) }
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.0.set(false);
    }
}

let turn = Turn::default();
let run = turn.take();
assert!(run.is_some());
assert!(turn.take().is_none(), "a second run, or a reset, is turned away");
drop(run);
assert!(turn.take().is_some(), "the next one gets its turn");
```

Three things follow from a run that others can interrupt:

- **It stops at the log's end as it was when the run began.** An event saved
  meanwhile is left for the next run. If saving an event is what starts your runs,
  a run that is turned away must arrange another, such as with an alarm. Otherwise
  the view stays behind until something else starts one.
- **`commit_sync` beside an append needs no flag**, if you follow the steps in the
  next section. While a run is asleep it has an event it has not committed, so
  `is_violated_sync` says that the view is behind, and you append without the row.
- **It still spends the object's CPU time.** If a replay of a very long log goes
  past the [CPU limit](https://developers.cloudflare.com/durable-objects/platform/limits/),
  count only on the chunks it committed before its last sleep. The next run starts
  after them. This has not been tried on a deployed object. Raise `limits.cpu_ms`
  as [a large restore](#restore-from-the-files) has to.

### Write the row in the append's own transaction

If a read straight after a write has to be current, commit the row in the same
transaction as the event, with `commit_sync` beside `append_sync`. Get two things
right, because nothing checks them for you:

- **Commit only when the projection has missed nothing.** Before the append, ask
  `is_violated_sync` whether an event the projection wants lies past its
  checkpoint. If one does, append without the row and let the runner catch up. Do
  not compare the checkpoint with the head of the log: the first event the
  projection does not want would leave them different for good. Build the query
  from the event's `EVENT_TYPES` and the projection's `scopes()`. If it leaves out
  something the projection reads, a missed event of that kind is skipped without
  an error.
- **Use the runner's name for the checkpoint.** For a view that `run_projection`
  also maintains, pass `checkpoint_id(&projection)`, not `projection.id()`. Under
  any other name the runner finds no checkpoint, replays the log over your rows,
  and doubles every total.

The documentation of `commit_sync` has the whole sequence as an example.

## See how the crate checks itself

You may want to know how much to trust this store. Like every store in the
project, it has to pass the conformance suite: the shared set of tests that
defines what a correct store does.

Its conformance test is one macro call, `event_store_conformance!`, with
`emit = happenstance_testkit::emit_wasm` and a `CloudflareFixture`, in
[`tests/durable_object_conformance.rs`](../crates/happenstance-cloudflare/tests/durable_object_conformance.rs).
`emit_wasm` wraps each test for `wasm-bindgen-test`, because the caller chooses
how the tests are run
([CF-23](../spec/SPECIFICATION.md#64-runtime-independence)).

The project's main build runs every event-store test that way on
`wasm32-unknown-unknown`, against a stand-in runtime backed by `node:sqlite`. The
fixture declines some capabilities, so the tests that need one report a skip; the
[crate's README](../crates/happenstance-cloudflare/README.md) lists them, with
the reasons.

The same tests also run in a real Durable Object, through
[`harness/workerd`](../harness/workerd/README.md): once under a local `workerd`,
and once on an object deployed to Cloudflare. That covers what the stand-in
cannot: the isolate, the I/O gate and the platform's own SQLite limits.

If you are writing a store of your own for a runtime like this one,
[pass the conformance suite](pass-conformance-suite.md) shows how to choose the
test wrapper, `emit_wasm` among them.

## What has not been proven yet

The crate's README is candid that this store has the thinnest evidence of the
four published adapters. Before you rely on it, know these gaps:

- **Eviction and hibernation are checked locally, not on Cloudflare.** Under a
  local `workerd`, five tests write before the object is evicted or hibernates
  and check afterwards: acknowledged writes are still there under the same
  `EventId`s, and a condition captured before the restart still holds. On the
  deployed object the hibernation run is recorded, not asserted, because
  Cloudflare does not document its timing. A local restart also leaves the wasm
  instance running, so it does not show what happens to state held in globals
  (`harness/workerd/README.md`, *What it discharges, and what it does not*).
- **The memory ceiling has not been reached.** No run shows what the store does
  when the object runs out of memory.
- **A real bookmark restore runs only on a deployed object.** The re-mint is
  tested against a simulated restore in the crate's Node host. The `workerd`
  job also restores a deployed object from a bookmark and checks whether an
  `EventId` is reissued, with and without the re-mint. A wrong answer fails the
  job; a restore that never lands is only recorded. No merge waits for
  it: the deployed run is started by hand, and local `workerd` cannot do it,
  because it does not implement a restore.
- **The three capacity ceilings are policy.** The physical wall behind them was
  never located.
- **The concurrency and model tests do not run here.** The concurrency tests
  need OS threads and a `Send` store. The model tests, which generate random
  operation sequences, sit behind the testkit's `proptest` feature, which is not
  available on this target.
- **The projection store has not run on a deployed object yet.** Its conformance
  tests run under the stand-in and a local `workerd`. The deployed run includes
  them, but somebody has to start it.
- **Wiring the class into a Worker is not covered.** The Worker's entry point,
  its `wrangler.toml` and the class's bindings belong to Cloudflare's platform,
  and no crate here documents them. [`harness/workerd`](../harness/workerd/README.md)
  has a working set, and its README says why its entry point is JavaScript.
