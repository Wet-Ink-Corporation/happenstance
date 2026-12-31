# Security

## Reporting a vulnerability

**Email <security@wet-ink.net>.** That is the channel that works today, and it
reaches the maintainers privately.

**If you would rather use GitHub's private vulnerability reporting**, open the
[Security tab](https://github.com/Wet-Ink-Corporation/happenstance/security/advisories)
and choose *Report a vulnerability*. It is the better mechanism where it is
available: it keeps the report, the fix and the advisory in one thread.

**Please do not open a public issue for a vulnerability**, and please do not send
a proof of concept to a public discussion. Everything else in this project is
deliberately in the open — the specification, the backlog, the evidence behind
every decision — and this is the one exception.

Expect an acknowledgement within a few days. This is a small project and there is
no on-call rota; if you have had no reply within a week, assume the notification
was missed rather than ignored, and say so — on the same thread, or by email.

## What is in scope

The nine crates this repository publishes, at their published versions:

- `happenstance`
- `happenstance-core`
- `happenstance-testkit`
- `happenstance-sqlite`
- `happenstance-cloudflare`
- `happenstance-postgres`
- `happenstance-neon`
- `happenstance-sync`
- `happenstance-sync-testkit`

The last two joined this list at `0.4.4`, their first release. Before that the
only thing under either name on crates.io was a `0.0.0` placeholder.

`happenstance-postgres` and `happenstance-neon` joined this list at `0.2.0`.
Before that the only thing under either name on crates.io was a `0.0.0`
placeholder with no functionality and no dependencies — it never linked a driver
and never put anything in front of a consumer. **A report against a `0.0.0`
placeholder is a report against nothing**; if you are looking at one, you are
looking at a version that predates the crate.

Two notes on `happenstance-cloudflare`, because it is the member of that list
whose evidence is thinnest and you should know that before you weigh a finding
against it. It passes the conformance suite under a `node:sqlite`-backed shim
rather than under `workerd` itself — `.kb/open-questions/no-workerd-class-runner-in-the-gate.md`
is the standing record of what that does and does not establish — and it is
`wasm32`-only, so nothing in the host test matrix exercises it. Findings there
are especially welcome for exactly that reason.

Things worth reporting, because they are what this library is *for*:

- **A conformance rule that passes an unsound store.** The suite is the thing
  that decides whether an adapter is safe to depend on, so a rule that can be
  satisfied by an implementation which loses a write, admits two conflicting
  appends, or reports a position it did not assign, is a defect in the guarantee
  itself and not merely a weak test.
- **An append condition that admits a write it should reject**, or a read that
  returns events a query did not nominate.
- **A projection commit that separates the read-model write from its
  checkpoint**, since the whole point of that port is that they are one unit of
  work.
- Anything that lets untrusted event payloads affect control flow. Payloads are
  opaque bytes to `happenstance-core` by design; if that has stopped being true
  somewhere, it is a bug worth hearing about.

## What is out of scope

- **Denial of service through deliberate resource exhaustion** — an unbounded
  query against a store you control, a batch sized to exhaust memory. The limits
  a store enforces are documented per adapter and are a configuration question
  rather than a vulnerability.
- **`todo!()` in a crate marked a stub** in [`README.md`](README.md)'s status
  table. Those crates are not published and are documented as unfinished.
- **The testkit's own fault-injection stores.** `FaultyStore`, `GappyMemoryStore`
  and the mutant registry exist to misbehave; that is their job.

## Supported versions

Pre-1.0, and honestly so. There is no long-term support branch and no
backporting: a fix lands in the next release, and the release before it is not
patched. Pin an exact version and read [`CHANGELOG.md`](CHANGELOG.md) at each
upgrade.

`0.2.0` was the first stable release and `0.9.0` is current; what each promises
is worth being exact about. The `EventStore` clauses marked `[FROZEN]` in
[`spec/SPECIFICATION.md`](spec/SPECIFICATION.md) are semver-binding from
`0.2.0`. `ProjectionStore` was **not** at `0.2.0` — it shipped behind an
off-by-default `unstable-projection` feature with a documented semver exemption
— and **is from `0.3.0`**: adapters at both ends of its batch-shape axis passed
its conformance suite and ADR-0063 lifted the gate. The typed projection
*runner* was exempt behind `happenstance`'s feature of the same name through
`0.4.x`, and **is not from `0.5.0`**, which removed that feature: a breaking
change to the runner is now a violation of this table like any other.

| Version | Supported |
|---|---|
| `0.9.0` | ✅ current |
| `0.8.0` | ❌ superseded by `0.9.0`, a breaking release that fixes lost and skipped events: on `happenstance-postgres` and `happenstance-neon` a read model could miss an event for good, and a concurrent write could get past an append condition (#570, #571); a synced SQLite store could reuse an event identity after a power cut (#572); and a pull stalled behind an oversized write (#565). Postgres and Neon need every `0.8` process stopped before the migration; [`docs/upgrading-to-0-9.md`](docs/upgrading-to-0-9.md) |
| `0.7.0` | ❌ superseded by `0.8.0`, a breaking release: a typed projection's checkpoint is pinned to its source store, so `run_projection` and `run_fan_out` take a `Source` and stop with `ProjectionError::SourceChanged` against another store; ingest skips an event its store recorded as removed (SY-40), which moves `happenstance-sqlite` to schema version 3 and adds a migration 4 to `happenstance-postgres` and `happenstance-neon`; and `sync_peer_conformance!` requires a stated `COMPACTION` declension; [`docs/upgrading-to-0-8.md`](docs/upgrading-to-0-8.md) |
| `0.6.0` | ❌ superseded by `0.7.0`, a breaking release: `happenstance-sync` gains the adjudication hook and reports a retention gap as the fifth failure class, `Reseed`, which `SyncError::BelowRetentionFloor` now carries instead of `Stop`; `RemoteSyncPeer` refuses an over-limit push before sending it; and both testkits gain rules, the sync-testkit failing a fixture that leaves `REOPEN` at its default declension; [`docs/upgrading-to-0-7.md`](docs/upgrading-to-0-7.md) is the way across |
| `0.5.1` | ❌ superseded by `0.6.0`, a breaking release: `happenstance-sync` gains its runner and network peers, the sync wire format is version 3 (every peer upgrades together), and each event store's schema moves for write groups (`happenstance-postgres` and `happenstance-neon`: migrate, then deploy); [`docs/upgrading-to-0-6.md`](docs/upgrading-to-0-6.md) is the way across |
| `0.5.0` | ❌ superseded by `0.5.1`, a documentation and tooling release with no API change: rustdoc that builds again (`happenstance-testkit` under its default features, `happenstance-neon` with `--no-default-features`), stale feature comments corrected, and a rebuild how-to that drives the runner |
| `0.4.6` | ❌ superseded by `0.5.0`, a breaking release: the typed projection runner leaves `happenstance`'s `unstable-projection` feature, which is removed, with an `async` `apply`, its own `type Error`, a `Chunk` and a derived checkpoint id; [`docs/upgrading-to-0-5.md`](docs/upgrading-to-0-5.md) is the way across |
| `0.4.5` | ❌ superseded by `0.4.6`, an additive release with one narrowing: `happenstance-core` gains `StoreLimit::TagsPerBatch` and `MIN_SUPPORTED_TAGS_PER_BATCH`, `happenstance-testkit` gains `Fixture::settle_frontier` and `Fixture::MAX_TAGS_PER_BATCH`, and `happenstance-cloudflare` now refuses a call carrying more than 262,144 tags |
| `0.4.4` | ❌ superseded by `0.4.5`, an additive release: `happenstance-sqlite` gains `SqliteEventStore::open_on` and `remint_identity_on` for a caller-configured connection, and an ingest that lands nothing no longer advances positions |
| `0.4.3` | ❌ superseded by `0.4.4`, an additive release: the first of `happenstance-sync` and `happenstance-sync-testkit`, and a `sync` feature on every adapter |
| `0.4.2` | ❌ superseded by `0.4.3`, an additive release adding `CloudflareEventStore::remint_identity`; `happenstance-cloudflare` now reads its `StoreId` on every append |
| `0.4.1` | ❌ superseded by `0.4.2`, an additive release; it deprecates `AppendCondition::after` and `after_opt`, which are kept through 1.x, and `happenstance-cloudflare` now refuses metadata over 512 KiB |
| `0.4.0` | ❌ superseded by `0.4.1`, a patch release with no API change |
| `0.3.x` | ❌ superseded by `0.4.0`, a breaking release; [`docs/upgrading-to-0-4.md`](docs/upgrading-to-0-4.md) is the way across |
| `0.2.0` | ❌ superseded by `0.3.0`; its `unstable-projection` surface was exempt and has moved |
| `0.2.0-alpha.*` | ❌ yanked at the `0.2.0` release |
| anything earlier | ❌ |

## Disclosure

Report privately, and we will agree a disclosure date with you once there is a
fix or a decision not to fix. If a report turns out to describe intended
behaviour, that answer comes with the reasoning and, where it belongs, a
specification clause — this project's habit is to write down why, not merely
what.
