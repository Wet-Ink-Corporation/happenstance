# Upgrading from 0.9 to 1.0

> **Answers:** `how-to` — How do I move my code from 0.9 to 1.0, and what should I check first?

This page is for you if your project depends on happenstance 0.9 and you want to
move to 1.0, or to its release candidate, `1.0.0-rc.1`. By the end you will know
whether either of the two breaking changes affects you, and what to do about it.

**Code that builds against 0.9 should build against 1.0 unchanged.** Both changes
are in what the library does while it runs, so the compiler will not point them
out. Two fixes also [refuse something that 0.9 accepted](#what-10-refuses-that-09-accepted),
and most code meets neither. No database needs a migration, and the message
format between two synced stores is the same, so you can upgrade either side
first.

Coming from 0.8? [Move to 0.9](upgrading-to-0-9.md) first. That step can need a
stop.

## Pick up the version

Cargo does not choose a release candidate by itself, so name it in full:

```toml
happenstance = "1.0.0-rc.1"
happenstance-sqlite = "1.0.0-rc.1"
```

Move every happenstance crate you use in the same change. Once 1.0.0 is out,
`cargo update` takes you from the candidate to it.

## How to use this page

| If you | Read |
| --- | --- |
| keep read models with `run_projection` or `run_fan_out` | [a changed projection stops](#a-changed-projection-stops) |
| have two projections that share a name | [two projections that share a name](#two-projections-that-share-a-name) |
| sync stores | [a refused write stops only the push](#a-refused-write-stops-only-the-push) |
| write `COMMIT` or `ROLLBACK` inside a projection | [a projection can't end its transaction](#a-projection-cant-end-its-transaction) |
| build sync messages yourself, or match on the error for a refused push | [a push with too many parts](#a-push-with-too-many-parts) |
| maintain an adapter | [the testkits](#the-testkits) |

If none of these is you, change the version and you are done.

## A changed projection stops

**What changed.** A projection reads the log through a query, made from its event
types and its scope. Add an event type or change the scope, and that query
changes. In 0.9 the next run started again from the first event, over the rows the
old query had built. Counts doubled, rows from a dropped scope stayed, and the run
returned `Ok`.

In 1.0 that run stops with `ProjectionError::QueryChanged` and applies nothing. It
waits for you to clear the view
([ADR-0131](../.kb/decisions/0131-a-changed-query-stops-the-run.md)).

**What to do.**

1. **Don't change a projection in the deploy that brings 1.0 in.** The stop works
   because each run records its query, and a view that 0.9 built has no record
   yet. Its first run on 1.0 takes the query it is given as the right one. Deploy
   1.0 first and let every view run once. Then deploy the change.
2. **When you do change one, clear the view and let it start again.** The steps are
   in [when the query changes](rebuild-a-read-model.md#when-the-query-changes).
   Stop every process that runs the old build before you take them.
3. **If you run a projection by hand**, match on the new error. A loop that retries
   every error would meet this one forever. It does not pass until you clear the
   view.

A projection whose `apply` was safe to repeat used to get away with the replay. It
stops now too, and needs the same steps.

**If you protect a view from being reset** on SQLite, protect
`query_checkpoint_id(&projection)` as well as `checkpoint_id(&projection)`. A view
is now cleared under that id.

**What it costs.** Each run reads one more checkpoint, and a view's first run on
1.0 makes one more empty commit.

### Two projections that share a name

In 0.9 two projections could have one name and differ in scope or event types. In
1.0 a name has one query, so the second one to run stops with `QueryChanged`.

**What to do before you deploy.** Give one of them a new name. A new name starts
from the first event and would count its old rows again, so carry its place across
first. The documentation of
[`query_checkpoint_id`](https://docs.rs/happenstance/1.0.0-rc.1/happenstance/fn.query_checkpoint_id.html)
has the program, under *Keeping a view's place under a new name*.

## A refused write stops only the push

**What changed.** A device can hold a write that the far side will never take, one
over its size limit for example. In 0.9 that stopped the whole edge, so the device
also stopped receiving what everyone else wrote. In 1.0 the edge stops sending and
goes on receiving. Its state is the new `EdgeState::PushParked`.

An event the *device* can never store still stops both directions, as
`EdgeState::Parked`.

**What to do.**

- **Find your alarm for a stuck device.** In 0.9 every later step returned
  `StepError::Parked`. Now only the step that meets the refusal returns an error,
  and later steps return `Ok` with `pushed` at 0. An alarm that waits for a
  repeated error goes quiet, so read the state.
- **Find any loop that waits for `is_synced()`.** It stays `false` while the push
  is stuck, so the loop has to end on the new state too.
- **Don't decide from the error's class alone.** A refused push of several writes is
  halved until the bad one is found, so that the good ones before it get through.
  A step can return several refusals of class `Park` while the edge is still
  `Running`.

This reads the state:

```rust
use happenstance_sync::runner::{Edge, EdgeState, SyncStatus};

/// Whether this device needs somebody to look at it.
fn needs_attention(status: &SyncStatus) -> bool {
    !matches!(status.state, EdgeState::Running)
}

/// Whether there is nothing left to wait for.
fn finished(status: &SyncStatus) -> bool {
    status.is_synced() || needs_attention(status)
}

# fn main() {
// The type is the far side's resume token. It is usually inferred.
let edge = Edge::<u64>::new();
assert!(!needs_attention(edge.status()));
assert!(!finished(edge.status()), "it has not synced yet");
# }
```

The refused write is safe in the device's own log.
[When central can never take a write](sync-a-device.md#when-central-can-never-take-a-write)
says how to send it again once the limit has been raised.

**Two counts are smaller.** An edge no longer sends back what it has just received,
so `Stepped::pushed` and `SyncStatus::pending` count fewer events. Nothing needs
changing unless a test of yours asserts on the exact number.

## What 1.0 refuses that 0.9 accepted

### A projection can't end its transaction

A projection's rows and its checkpoint are saved in one transaction, which the
store opens and commits. On SQLite, Postgres and Neon, 0.9 also ran a statement in
your batch that ended it. After a `COMMIT`, the rows before it were saved even if
the checkpoint was not. After a `ROLLBACK`, they were lost and the checkpoint still
moved on. Postgres reported success either way.

In 1.0 such a statement is refused with the store's new `EndsTransaction` error,
and neither the rows nor the checkpoint move. `SAVEPOINT`, and a rollback to one,
still work.

**What to do.** Search what your projections send for `COMMIT`, `END`, `ABORT` and
`ROLLBACK`, and take out any that is not about a savepoint. If you find one, don't
trust the view it was building. [Rebuild it](rebuild-a-read-model.md).

### A push with too many parts

The side that receives a push now counts its parts before it decodes it. A part is
an event, a group, a tag or a piece of a guard. Over the limit, which is 524,288 by
default, the push is refused with the new `StorePeerError::TooManyParts`. A device
whose events live in one of the library's databases never sends that many, so this
concerns you only if you build messages yourself.

The refusal asks the sender to split the push, and the edge does that by itself. So
does a push of too many events that also holds one event over the size limit: 0.9
answered `Park` at once, and 1.0 answers `Split` first, and `Park` when the large
event is sent alone.

## The testkits

A new rule is skipped until your fixture says that it applies, so an adapter that
passes on 0.9 should pass on 1.0.
Pin each one exactly, `=1.0.0-rc.1`, as before.

## If you need to go back

You can go back to 0.9, because nothing stored has changed shape. 0.9 ignores the
record a view now keeps of its query. If you changed a projection on 1.0 and
cleared its view, going back is the same change again, and 0.9 will not stop you:
clear the view from the 0.9 build, as you did on 1.0. Clear it again when you
return to 1.0, because the record would then match and nothing would stop the run.

Everything else in this release is an addition. The
[changelog](../CHANGELOG.md) lists them.
