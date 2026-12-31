# happenstance-sync

The replication port for [happenstance](https://github.com/Wet-Ink-Corporation/happenstance):
the `SyncPeer` and `IngestStore` traits, the wire messages that travel between
two stores, and an in-memory reference peer and ingest store to test against.

New to happenstance? [The happenstance guide](https://wet-ink-corporation.github.io/happenstance/)
explains event sourcing and dynamic consistency boundaries from the beginning,
with programs you can run.

> **Status: published, and built against real peers.** Phase 13 built the runner
> and the network peers on top of the port, and they ship from `0.6.0`:
>
> - **the runner** (#244): `runner::Edge` drives one edge, a step at a time or
>   through `Edge::run`, a loop the caller drives on its own runtime with a
>   seeded, jittered, capped backoff. It acts on each failure class, bounds what
>   it holds in memory, and stops when the far side answers as a new store
>   incarnation, never touching the local log. Its watermark is kept through
>   the projection port in the caller's batch (`runner::Watermark`, SY-31), and
>   a push carries the local log in the writes it was made of (SY-30, SY-39).
> - **network peers**: `StoreSyncPeer`, `serve_sync` and `RemoteSyncPeer` are a
>   network peer's two halves over an `Exchange` you supply (#117), and
>   `SendPeer` makes either a `SendSyncPeer` (#421). `happenstance-neon`'s
>   `NeonSyncPeer` (#131), `happenstance-cloudflare`'s Durable Object served
>   over HTTP (#130), and a `StoreSyncPeer` over `happenstance-postgres` each
>   pass `happenstance-sync-testkit`'s peer suite, and a native SQLite store
>   round-trips through all three with its payload bytes identical.
>
> Still to come: a peer set above the single edge, and an `Exchange` over a
> real network in a published crate. The adjudication hook SY-7 and SY-10
> waited on ships in `0.7.0` (#450): `runner::Adjudicate`, mounted on an edge or a
> `StoreSyncPeer`, and ADR-0108 froze both on it. So does SY-32's
> retention case (#158): a far side that has forgotten history an edge's token
> has not reached refuses it with the fifth failure class, `Reseed`, and the
> edge stops with `StopCause::RetentionGap` rather than converging on a subset
> in silence. ADR-0108 froze it, accepting that no real peer compacts yet.
>
> A `[FROZEN]` `SY` clause of the
> [specification](https://github.com/Wet-Ink-Corporation/happenstance/blob/main/spec/SPECIFICATION.md)
> binds this crate's semver as an `ES` clause binds `happenstance-core`'s.
> Every `SY` clause but one is `[FROZEN]`. SY-29 is
> `[PROVISIONAL]`, binding until the falsifier it names (ADR-0107, ADR-0108
> and ADR-0115 froze the rest). The version moves in lockstep with the rest of the
> workspace.

## Which stores implement the port

Each adapter implements `IngestStore` behind its own `sync` feature, which is
off by default:

| Adapter | Flavour |
|---|---|
| `happenstance-sqlite` | `SendIngestStore` |
| `happenstance-postgres` | `SendIngestStore` |
| `happenstance-neon` | `IngestStore` |
| `happenstance-cloudflare` | `IngestStore`, through `CloudflareIngestStore` |

Bind `IngestStore` in generic code, as you bind `EventStore`: it is the weaker
requirement and accepts both flavours.

A store the runner pushes from, or a `StoreSyncPeer` serves, also implements
`WriteGroupStore`, which reads the log back in the writes that made it
(SY-39, #420), so a push never tears one. `happenstance-sqlite` implements it
behind `sync`, as `SendWriteGroupStore`, over its migration 2;
`happenstance-postgres` as `SendWriteGroupStore`, and `happenstance-neon` and
`happenstance-cloudflare` (through `CloudflareIngestStore`) as the bare flavour.

## Back up a log to a file

The `backup` feature, off by default, writes a log to a file and restores a new
store from it, over the same two ports (#557). A damaged or incomplete file is
refused before anything is written. The module's documentation has the program
and the file format.

## Use

Code that lands a pulled batch is written once against the port, and runs on
any store that implements it:

```rust
use happenstance_core::{Event, EventId, RecordedAt, SequencePosition, StoreId};
use happenstance_sync::{IngestError, IngestGroup, IngestStore, Ingested, ReplicatedEvent};

/// Lands one batch another store minted. Ingest never refuses an event for
/// what it says (SY-1); it skips one it already holds (SY-11).
async fn land<S: IngestStore>(
    store: &S,
    batch: &[ReplicatedEvent],
) -> Result<Ingested, IngestError<S::Error>> {
    store.ingest(&[IngestGroup::new(batch, &[])]).await
}

# #[cfg(feature = "memory")]
# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn core::error::Error>> {
let store = happenstance_sync::MemoryIngestStore::new();
let origin = StoreId::from_bytes([7; 16]);
let shipped = ReplicatedEvent::new(
    EventId::new(origin, SequencePosition::new(4).ok_or("position zero")?),
    RecordedAt::from_millis(1_700_000_000_000),
    Event::new("Shipped", &b"opaque"[..])?,
);

assert_eq!(land(&store, core::slice::from_ref(&shipped)).await?.appended, 1);
// Delivered twice, landed once.
assert_eq!(land(&store, core::slice::from_ref(&shipped)).await?.skipped, 1);
# Ok(())
# }
# #[cfg(not(feature = "memory"))]
# fn main() {}
```

## Features

- **`memory`**, off by default: `MemorySyncPeer` and `MemoryIngestStore`, the
  in-memory reference peer and ingest store, for tests and doctests. It turns
  on `happenstance-core/memory`. No deployment replicates to a peer in its own
  memory, so nothing else should need it.

Payloads are never decoded: a peer forwards the bytes it was given (SY-35), so
this crate needs none of your domain types.

## Minimum supported Rust version

Rust **1.97.1**, the `rust-version` this crate declares
([ADR-0029](https://github.com/Wet-Ink-Corporation/happenstance/blob/main/.kb/decisions/0029-msrv-raised-to-1-97-1.md)).
After `1.0.0` the floor rises only in a minor release, never a patch; only to a
Rust stable at least six months old on the day that minor ships; and always with
a `CHANGELOG.md` entry naming the old floor, the new one and what forced it
([ADR-0067](https://github.com/Wet-Ink-Corporation/happenstance/blob/main/.kb/decisions/0067-msrv-after-1-0-rises-are-bounded.md)).

Before `1.0.0`, a rise ships in a `0.x` minor, which a `"0.x"` requirement never
resolves across
([ADR-0037](https://github.com/Wet-Ink-Corporation/happenstance/blob/main/.kb/decisions/0037-msrv-becomes-a-promise-at-0-2-0.md)).
From `1.0.0`, what keeps a rise from reaching you is your workspace's resolver,
not this crate's: under `resolver = "3"`, the default for an edition-2024 root,
or with `resolver.incompatible-rust-versions = "fallback"` set, Cargo prefers
the newest version whose `rust-version` your lowest `package.rust-version` (or
your `rustc`, if you declare none) satisfies, and `cargo update` says so by
printing *to latest Rust 1.xx compatible versions* where resolver 2 prints *to
latest compatible versions*. On resolver 2, only your lockfile holds you back.

## Licence

MIT OR Apache-2.0.
