# Upgrading from 0.6 to 0.7

> **Answers:** `how-to` — How do I move my code from 0.6 to 0.7?

This page is for you if your project depends on happenstance 0.6 and either
replicates between stores or maintains an adapter, and you want to move to 0.7.
By the end your code will act on two refusals it used to see in another form,
and your adapter's test suite will be green again.

If you do neither, change the version number and you are done. `happenstance`,
`happenstance-core` and the four database adapters change no public item in 0.7.

Nothing in 0.7 changes a signature, a message on the wire or a schema. Code
written against 0.6 compiles unchanged, peers can upgrade in any order, and no
store migrates. What changes is which error you get, and what the conformance
suites ask of a fixture.

## How to use this page

Read the sections in the table that apply to you. Each says what changed and
what to do.

| If you | Read |
| --- | --- |
| match on how a sync edge stopped, or on a failure's class | [a retention gap has a class of its own](#a-retention-gap-has-a-class-of-its-own-h1) |
| give `MemorySyncPeer` a `retention_floor` | [the memory peer reports its own floor](#the-memory-peer-reports-its-own-floor-h2) |
| push through `RemoteSyncPeer` or `SendPeer` | [an oversized push is refused before it is sent](#an-oversized-push-is-refused-before-it-is-sent-h3) |
| mount `sync_peer_conformance!` | [a sync fixture states whether it can reopen](#a-sync-fixture-states-whether-it-can-reopen-h4) |
| mount any conformance suite | [the new rules](#the-new-rules-h5-h6) |

Each heading ends with a bracketed id, such as **[H1]**. That is the row for
this change in the [`0.7.0` trace table](../CHANGELOG.md#070-trace), which gives
the decision behind it.

About the code on this page: blocks tagged `rust` are compiled and run against
this release by the project's build. Blocks tagged `text` are not compiled, and
each one says what it is.

## A retention gap has a class of its own **[H1]**

**What changed.** A far side can delete old history. If your edge's resume token
points below what it still holds, it can't send you everything you are missing.
In 0.6 that refusal had the class `Stop`, the same as a wrong credential, and
the edge ended on `StopCause::Failure`. In 0.7 its class is
`FailureClass::Reseed` and the edge ends on `StopCause::RetentionGap`, which
carries the far side's floor
([SY-32](../spec/SPECIFICATION.md#510-retention-across-a-peer-set-and-refusal)).

**What to change.** Look for code that treats every stopped edge as a
configuration problem. Give `RetentionGap` its own arm: the remedy is to seed
the device again from a full copy, or to accept the gap. Both enums are
`#[non_exhaustive]`, so your `match` already has a wildcard arm and the compiler
won't point at it. `SyncStatus::retention_gap()` reads the same fact.

The program below makes the memory peer forget its first event, and shows a pull
from the start refused with the new class:

```rust
use happenstance_core::{Event, EventId, RecordedAt, SequencePosition, StoreId};
use happenstance_sync::{Classify, EventGroup, FailureClass, MemorySyncPeer};
use happenstance_sync::{PushBatch, ReplicatedEvent, SyncPeer};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn core::error::Error>> {
    let till = StoreId::from_bytes([1; 16]);
    let sold = |position, millis| -> Result<EventGroup, Box<dyn core::error::Error>> {
        let position = SequencePosition::new(position).ok_or("positions start at 1")?;
        Ok(EventGroup::new(
            None,
            vec![ReplicatedEvent::new(
                EventId::new(till, position),
                RecordedAt::from_millis(millis),
                Event::new("Sold", &b"{}"[..])?,
            )],
        ))
    };

    let far = MemorySyncPeer::new(StoreId::from_bytes([2; 16]));
    far.push(&PushBatch::new(vec![sold(1, 1_000)?, sold(2, 9_000)?])).await?;
    far.compact_recorded_before(RecordedAt::from_millis(5_000))?;

    let Err(refused) = far.pull(None).await else {
        return Err("a pull from the start must be refused".into());
    };
    assert_eq!(refused.class(), FailureClass::Reseed);
    assert!(far.limits().retention_floor.is_some(), "and it says what it forgot");
    Ok(())
}
```

A Durable Object that serves an edge over HTTP answers this refusal with status
400, which the client reads back as `Stop`. That is safe, but it does not name
the gap.

## The memory peer reports its own floor **[H2]**

**What changed.** `MemorySyncPeer::with_limits` ignores the `retention_floor` in
the limits you give it. `limits().retention_floor` is `None` until the peer's
own compaction sets one. In 0.6 it repeated your value and enforced nothing.

**What to change.** A test that set a floor to imitate a peer with deleted
history must delete some: call `compact_recorded_before`, as the program above
does.

## An oversized push is refused before it is sent **[H3]**

**What changed.** `RemoteSyncPeer::push`, and `SendPeer` over it, checks a batch
against the limits you declared for the far side, and refuses one that doesn't
fit without sending it. In 0.6 it sent the batch, and the far side's refusal
came back inside `RemoteError::Exchange`.

**What to change.** Code that looked inside `RemoteError::Exchange` for an
oversized push needs arms for the three new variants. The classes are the ones
the far side answered with, so code that acts on the class needs no change:

| Variant | Class |
| --- | --- |
| `RemoteError::EventTooLarge` | `Park` |
| `RemoteError::TooManyEvents` | `Split` |
| `RemoteError::BatchTooLarge` | `Split` |

Keep the old arm as well. A client that declares wider limits than its far side
enforces still sends the batch, and still hears about it through `Exchange`.

The transport below fails the program if anything reaches it:

```rust
use happenstance_core::{Event, EventId, RecordedAt, SequencePosition, StoreId};
use happenstance_sync::wire::Route;
use happenstance_sync::{Classify, EventGroup, Exchange, FailureClass, PeerLimits};
use happenstance_sync::{PushBatch, RemoteError, RemoteSyncPeer, ReplicatedEvent, SyncPeer};

#[derive(Debug, thiserror::Error)]
#[error("the push was sent")]
struct Sent;

impl Classify for Sent {
    fn class(&self) -> FailureClass {
        FailureClass::Stop
    }
}

struct Untouched;

impl Exchange for Untouched {
    type Error = Sent;
    async fn exchange(&self, _: Route, _: Vec<u8>) -> Result<Vec<u8>, Sent> {
        Err(Sent)
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn core::error::Error>> {
    let limits = PeerLimits::minimum();
    let too_big = vec![b'x'; limits.max_event_bytes + 1];
    let batch = PushBatch::new(vec![EventGroup::new(
        None,
        vec![ReplicatedEvent::new(
            EventId::new(StoreId::from_bytes([1; 16]), SequencePosition::FIRST),
            RecordedAt::from_millis(0),
            Event::new("Photographed", too_big)?,
        )],
    )]);

    let Err(refused) = RemoteSyncPeer::new(Untouched, limits).push(&batch).await else {
        return Err("an event over the limit must be refused".into());
    };
    assert!(matches!(refused, RemoteError::EventTooLarge { .. }));
    assert_eq!(refused.class(), FailureClass::Park);
    Ok(())
}
```

## A sync fixture states whether it can reopen **[H4]**

This applies only if you maintain a peer adapter and mount
`happenstance_sync_testkit::sync_peer_conformance!` against your own fixture.

**What changed.** The macro emits one more test,
`every_declined_capability_is_stated_by_this_fixture`. It fails a `SyncFixture`
that says nothing about the new `REOPEN` capability.

**What to change.** Add one constant. If your peer keeps nothing outside the
process, decline it in your own words. Not compiled here:

```text
impl SyncFixture for MyFixture {
    const REOPEN: Capability = Capability::declined(
        "this peer lives in memory, so there is nothing to reopen",
    );
    // ...
}
```

If your peer is durable, declare `Capability::SUPPORTED` and override `reopen`
to close every handle and open the storage again. The suite then checks that
what the peer acknowledged is still there. On `wasm32`, add `wasm-bindgen-test`
to your `dev-dependencies` if the ingest family hasn't already made you: the
emitted test names it.

## The new rules **[H5, H6]**

**What changed.** Both testkits gain rules, and a rule your adapter has not met
can turn a passing suite red.

- `happenstance-testkit`: three event-store rules about events deleted outside
  the port. They run only for a fixture that grants the new `Fixture::REMOVAL`.
- `happenstance-sync-testkit`: `retention_gap_is_reported_not_silent`, which
  runs only for a fixture that grants `COMPACTION`, and
  `convergent_projection_cannot_observe_local_position`, which you call yourself.

**What to change.** Nothing, unless your CI fails on a skipped rule. Then either
grant the capability or allow the skip by the reason it prints. If a retention
job deletes from your store, grant `REMOVAL`: those rules check that a deleted
position is never handed out again. Pin `happenstance-sync-testkit` exactly
(`=0.7.0`), because a new rule is a minor release for it.
