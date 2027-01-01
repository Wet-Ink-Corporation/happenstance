# CLAUDE.md

Operating notes for AI assistants working in this repository. Read this before
changing anything. It holds rules, a map and commands. History lives in the records
it links to; its own longer text is
[this file at `53b6554d`](https://github.com/Wet-Ink-Corporation/happenstance/blob/53b6554d/CLAUDE.md).

## What this is

A storage-agnostic, [DCB-compliant](https://dcb.events/specification/) event
sourcing library. `happenstance-core` defines the contract, adapter crates implement
it, and `happenstance-testkit` decides whether they did. `happenstance` is the typed
layer an application uses: codecs, typed events and decision models over the
contract ([ADR-0006](.kb/decisions/0006-bare-name-to-the-typed-layer.md)).

## Who you are working with

The owner has 25+ years in distributed systems, databases and enterprise
architecture, is fluent in C#, Python and JavaScript, and is **new to idiomatic
Rust**.

Do not explain event sourcing, CQRS, consistency boundaries or concurrency control.
**Do** explain Rust-specific reasoning: why a newtype instead of an alias, what
coherence refuses, why a lint is on, why a lifetime is where it is. When a construct
is unusual, say what the alternative was and why it lost.

## Repository map

`cargo xtask lints` holds this list to the tree. Each crate's own root says what is
built and what is not.

```
crates/happenstance-core/          the contract: types, ports, errors, in-memory store
crates/happenstance/               the typed layer: codecs, decisions, projection runner
crates/happenstance-testkit/       the conformance suite every adapter must pass
crates/happenstance-sqlite/        event store and projection store on rusqlite
crates/happenstance-sqlite-wasm/   both stores on SQLite in a web browser. unpublished, no sync
crates/happenstance-cloudflare/    Durable Object store. the only !Send store. wasm32
crates/happenstance-postgres/      sqlx stores whose writers are not serialised, and
                                   LivePostgresProjectionStore, a live transaction as a batch
crates/happenstance-neon/          Postgres over one-shot HTTP. host and wasm32
crates/happenstance-sync/          the replication port, its messages, the runner, two peers
crates/happenstance-sync-testkit/  the sync conformance suites
crates/happenstance-ladybug/       RETIRED (ADR-0078), outside the workspace. a frozen
                                   record: its files are cited by line
examples/course-subscriptions/     the canonical DCB example, in memory
examples/transfers-on-sqlite/      the command loop and a projection on one SQLite file
examples/outside-projection-adapter/  an adapter written from the published docs alone
examples/rebuilding-read-models/   backfill, promotion, reset, and a stalled view
examples/handles-and-quotas/       unique names, quotas and idempotent retries
examples/telemetry-across-codecs/  two codecs and an upcast event read by one fold
examples/tickets-over-http/        an HTTP API and a projection runner over one file
examples/stock-over-axum/          a small web API in axum on Postgres
examples/erasing-a-customer/       erasing personal data by dropping its key
examples/two-devices-one-seat/     the flagship: offline devices sync and compensate
harness/workerd/                   a real Durable Object that runs the suites under workerd
harness/sync-round-trip/           SQLite through Neon and Postgres peers and back
xtask/                             the gate, defined once
spec/                              SPECIFICATION.md, what is true now; E2E-CASES.md
standards/                         the Rust constitution, and the rules for docs pages
docs/                              user documentation and nothing else
site/                              the documentation site's shell; its text is docs/
runbook/                           the plan of record. start at runbook/handover.md
.kb/                               settled knowledge: decisions, concepts, open questions
references/                        evidence, binding nothing. adr/ holds the long records
experiments/                       reproducible measurements, not in the gate
benchmarks/                        the benchmark suite and its results
ops/                               scripts for the measurement host
scripts/                           release and tracker scripts
assets/                            images
RUNBOOK.md                         FROZEN. never shrink it: its line numbers are cited
.bklg/  .redkiln/                  FROZEN records. redkiln is retired: never run it here
.temper/                           plans for Rust changes
```

Published: `happenstance-core`, `happenstance`, `happenstance-testkit`,
`happenstance-sqlite`, `happenstance-cloudflare`, `happenstance-postgres`,
`happenstance-neon`, `happenstance-sync` and `happenstance-sync-testkit`. A crate
with `publish = false` says why in its own root.

**Dependency rule: everything depends on `happenstance-core`, which depends on
nothing in this workspace. No adapter may depend on another adapter.** One
exception, by design: `happenstance-sync` is a port crate, and peer adapters depend
on it as store adapters depend on the contract.

## Where the work lives

- **GitHub Issues is the tracker** for work items, blockers, bugs and findings
  ([ADR-0088](.kb/decisions/0088-github-issues-is-the-tracker.md)). A leaf PR says
  `Closes #N`. Labels: `.github/tracker.yml`. Unattended sessions follow
  [`runbook/afk.md`](runbook/afk.md).
- **[`runbook/`](runbook/README.md)** is the plan of record: status table, phase
  goals, exit criteria, roadmap. `cargo xtask lints` checks it offline; CI never
  calls the GitHub API. An epic closes with its row.
- **`.kb/`** is what is settled, one atom a file. **An accepted decision is
  immutable**: write a new atom that supersedes it. `cargo xtask lint-kb` enforces
  that against the base commit, so it needs full git history. In an accepted atom
  only `status`, `superseded_by`, `last_reviewed`, `source_paths`, `related` and a
  moved `path.ext:N` citation may change. Write atoms by hand: copy a neighbour's
  frontmatter, add it to its map in `.kb/maps/`, and delete its `.kb/_intake/` file.
- **A decision lives in two places on purpose.** Link the atom in `.kb/decisions/`;
  cite the long record in `references/adr/` by `file:line`. Never delete the second
  because the first exists: it holds the transcripts, tables and rejected options.

## Binding constraints

Changing one means writing a new ADR, not editing code around it.

1. **Never introduce `#[async_trait]`.** It injects `+ Send`, which makes the
   `wasm32` target impossible. Ports are defined once without a `Send` bound, and
   `trait_variant` derives the `Send` flavour. (ADR-0001)
2. **Never put `serde` in `happenstance-core`'s default features.** Payloads are
   opaque `Bytes`; the `serde` feature covers envelope types only, for replication.
   This binds the contract crate. `happenstance`, the typed layer, exists to encode,
   and does depend on `serde`. (ADR-0003)
3. **`EventStore::read` returns the stream at the top level and is not `async`.**
   Inside a future, the stream silently loses `+ Send` on the `Send` flavour. Two
   tests in `memory.rs` hold this, and it takes both:
   `send_flavour_stream_is_send_in_generic_code` and `spawns_from_generic`. If you
   find yourself deleting either, stop. (ADR-0001, ADR-0008)
4. **Bind `EventStore`, not `SendEventStore`, in generic code.** It is the weaker
   requirement and accepts both flavours. Import only one of the two names per
   module, because both in scope make method calls ambiguous.
5. **The MSRV is 1.97.1, and it is a promise to consumers.** Raising it is a breaking
   change that needs a decision record
   ([ADR-0029](.kb/decisions/0029-msrv-raised-to-1-97-1.md)). From `1.0.0` a rise
   ships only in a minor, only to a stable at least six months old, and with a
   changelog entry ([ADR-0067](.kb/decisions/0067-msrv-after-1-0-rises-are-bounded.md)).
   Several dependencies declare no `rust-version`, so only running the compiler
   finds a floor they break. Let-chains are available.

## The rule that matters

**Any new event store adapter must invoke the conformance suite and pass it before
it is considered to exist.**

```rust
happenstance_testkit::event_store_conformance!(MyFixture::new());
```

The expression builds a **`Fixture`**, not a store. One fixture instance is one
isolated backing store, and each `connect()` is one handle onto it. A fixture
declares what it can do as `Capability` constants, and a declined rule still runs and
reports the fixture's reason. `happenstance_testkit::fixtures::MemoryFixture` is the
reference.

If a rule seems wrong, fix the rule and explain why in the same change. Do not skip
it. Never assert on literal position values (`[1, 2, 3]`): the specification permits
gaps, so compare against positions the store assigned.

**A rule that no adapter can fail is decorative.** Before adding one, name a
plausible wrong implementation it rejects, and write that implementation into the
testkit's own `tests/` if one is not there. A new rule is a minor release for a
testkit.

**A port is only as well-designed as the *spread* of what implements it.** Before
freezing one, name the axis it is most likely wrong about and check that something in
the workspace sits at the other end. `happenstance-postgres` (writers not serialised)
and `happenstance-neon` (no connection, no interactive transaction, no cursor) are
there for that.

A stub crate uses real associated types and `todo!()` bodies, `publish = false`, and
a scoped `#![allow(clippy::todo)]` naming the phase that removes it. It is not an
adapter until it has run the suite.

## House style

**It lives in [`standards/rust/`](standards/rust/README.md), the Rust constitution.**
Read the router's trigger table and pull the one to three atoms your task needs; do
not load the corpus. `cargo xtask lint-constitution` checks its citations and shape,
and `cargo test -p xtask --doc` compiles its examples.

## Commands

```console
cargo xtask affected --base main    # while iterating: only what this diff could break
cargo xtask ci --fast               # for an intermediate step
cargo xtask ci                      # the whole gate. run it before saying "done"
cargo test --workspace --all-features
cargo xtask lints                   # the documentation and record checks
cargo xtask spec-trace              # the specification's cross-references
cargo xtask lint-kb                 # accepted decisions are unchanged
cargo xtask wasm                    # just the wasm32 checks
cargo xtask repoint --base main     # move path:line citations your edit shifted
cargo xtask site --no-api --serve   # the documentation site, locally (needs zola)
```

`xtask/src/main.rs` defines the gate once, and CI's `gate` job runs exactly that. A
step skips only when its tool is missing, and says so. CI alone also runs the MSRV,
semver, workerd, live Postgres and live Neon jobs (`.github/workflows/ci.yml`).

## Open questions, deliberately unresolved

[`spec/SPECIFICATION.md`](spec/SPECIFICATION.md) says what is **true now**: numbered
clauses, each with a maturity marker, the rule that checks it and the wrong
implementation it forbids. `cargo xtask spec-trace` holds those, and §7.1 has the
live count. [`runbook/`](runbook/README.md) says **who settles what is still open,
and when**. **Changing a `[FROZEN]` clause requires a new ADR, not an edit.** Where
this file disagrees with a clause, the clause wins.

Do not settle an open question in passing. Each needs its own pass, and probably its
own ADR. The list is [`.kb/open-questions/`](.kb/open-questions/), indexed in
[`.kb/maps/open-questions-index.md`](.kb/maps/open-questions-index.md); a clause that
is still open is marked `[PROVISIONAL]` or `[DEFERRED]` in the specification.
