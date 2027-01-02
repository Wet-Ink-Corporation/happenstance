# The Durable Object store-limit measurements

`CloudflareFixture` states three numbers — `MAX_EVENT_DATA_LEN`,
`MAX_TAGS_PER_EVENT` and `MAX_EVENTS_PER_BATCH` — and CF-40 makes each of them a
promise checked at **both** ends on every gate run: exactly that many accepted,
one more refused as `AppendError::ExceedsStoreLimit` naming the matching
`StoreLimit`, with nothing of the refused value left in the log.

This directory is where those numbers came from, kept so that the next person can
re-derive them without asking anybody. It exists because the alternative — three
literals in a fixture with a doc comment saying "measured" — is a label rather
than a citation, and six months from now it is indistinguishable from a guess.
The enforcing constant was in fact called `Ceilings::MEASURED` until 2026-08-20,
which is that failure arriving from inside this very work: the name told a reader
who never opened this file the one thing *The finding* below says is not true. It
is `Ceilings::DECLARED` now.
That is the failure [`experiments/wire-format`](../wire-format/README.md) was
written about, one measurement over.

## Running it

```console
$ cd experiments/durable-object-limits
$ CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUNNER=wasm-bindgen-test-runner \
    cargo test --target wasm32-unknown-unknown -- --nocapture
```

It needs the same two things every `wasm32` run in this repository needs, and
both fail confusingly when missing: a `wasm-bindgen-test-runner` matching the
locked `wasm-bindgen` exactly, and Node 24, because the Durable Object host opens
`node:sqlite` with workerd's `limits` and refuses to open on a Node without them.

**This is not a crate the workspace knows about.** `Cargo.toml` opens with a bare
`[workspace]` table, so cargo does not walk up and adopt it as a member; the root
`members` list is unchanged, the root `Cargo.lock` is never touched, and nothing
here runs under `cargo xtask ci`. CLAUDE.md's repository map is what that is
honouring — `experiments/` is *"measurements. reproducible, and not in the gate."*

What the gate checks on every invocation is the **promise**, not the search:
`append_reports_exceeded_store_limits` against the declared constants. Re-deriving
a boundary on every CI run would make the gate's outcome depend on a search rather
than on a declaration, which is the difference between a stable red and a flaky
one.

## Two phases, and running only one of them is how this goes wrong

**Phase A — where the runtime stops.** Statements issued through
`SqlStorage::exec` against the schema `CloudflareEventStore::migrate` created,
with the adapter's own ceiling check deliberately bypassed. Answers *is there a
wall, and where*.

**Phase B — where the adapter stops.** The same shapes through
`CloudflareEventStore::append`, which refuses above its declared ceilings before
issuing any SQL. Answers *is the declaration where it claims to be, and does the
refusal name the right `StoreLimit`*.

The first cut of this probe had only phase B — and it stopped being a measurement
the moment the adapter declared its ceilings. It dutifully reported 1 MiB, 1,024
and 1,024: the declaration, read back to itself. A probe that can only rediscover
the number it was given has the reproducible *form* of a measurement without the
thing itself.

## What was measured

Recorded verbatim in [`results/`](results/), from two consecutive runs whose
output is byte-identical.

| Environment | |
| --- | --- |
| rustc | 1.97.1 (8bab26f4f 2026-07-14) |
| `wasm-bindgen-test-runner` | 0.2.126 |
| Node | v24.18.0 |
| Adapter commit | `440bbac` (`every-rule-under-workerd`) |
| Host | `crates/happenstance-cloudflare/src/host.rs` — a `DurableObjectState`-shaped JS object over `node:sqlite`, reached through `worker`'s real bindings |

**M1 — the row's cost besides its payload.** `databaseSize` does not move at all
for one event carrying a 247-byte `event_type` and eight tags (28,672 → 28,672:
the first page has room), and moves by 139,264 bytes for 64 KiB of payload.
`databaseSize` is page-granular, so both are read as bounds rather than as byte
counts, and every declaration below treats them that way.

**M2A — the runtime's payload wall: not found.** Payloads doubled from 64 KiB to
8 MiB were all accepted and all read back byte-for-byte. No refusal at or below
four times the documented row cap.

**M2B — the adapter's declared boundary, kept.** 1,048,576 bytes accepted and
read back as 1,048,576; 1,048,577 refused as
`ExceedsStoreLimit { limit: EventDataLen }`.

**M3A — the runtime's tag wall: not found.** 16,384 `event_tag` rows for one
event, written directly, all accepted.

**M3B — the adapter's declared boundary, kept.** 1,024 tags accepted, producing
exactly 1,024 `event_tag` rows at a storage cost of 139,264 bytes; 1,025 refused
as `ExceedsStoreLimit { limit: TagsPerEvent }`.

**M4A — the runtime's batch wall: not found.** 8,192 consecutive event inserts in
one turn, all accepted.

**M4B — the adapter's declared boundary, kept.** A 1,024-event batch with one tag
each is accepted and issues **2,055** statements; 1,025 events refused as
`ExceedsStoreLimit { limit: EventsPerBatch }`.

*Since #563* the adapter writes several rows to a statement, so the count is no
longer 2,055: the same shape with two tags each went from 3,074 statements to 47
(`harness/workerd/test/write-cost.test.ts`, on `workerd`). The declared ceiling did
not move, and the figures above are left as this experiment measured them.

**M5 — the boundary is a constant.** A 2 MiB row is accepted both on a fresh
object and on one already holding a megabyte. CF-40's `[PROVISIONAL]` falsifier —
*a real adapter whose ceiling is not a constant* — did **not** fire.

## The finding, stated rather than buried

**On this host, no per-value wall exists inside the searchable range.** The
executing runtime is real SQLite reached through `worker`'s real bindings, but it
is a Node process rather than `workerd`, and it does not enforce the Durable
Object platform's documented caps. So the three declared numbers are *not* search
results, and this README will not pretend they are.

What they are is the adapter's own **declared refusal policy** — the phrase the
fixture, the crate documentation, `CHANGELOG.md`, the evidence package and the
enforcing constant `Ceilings::DECLARED` all use, deliberately in the same words —
derived as *documented platform cap minus this adapter's measured overhead* and
confirmed accepted on the executing runtime:

| Constant | Value | Derivation |
| --- | --- | --- |
| `MAX_EVENT_DATA_LEN` | 1,048,576 (1 MiB) | Half the documented 2 MiB row cap. The other half is the rest of the row: `event_type` ≤ 255 B, the canonical `tags` blob ≤ 256 KiB at the tag ceiling below, ADR-0014's `origin_store` + `origin_position` + `recorded_at`, and a `metadata` blob the contract does not bound at all. 16× the `MIN_SUPPORTED_EVENT_DATA_LEN` floor |
| `MAX_TAGS_PER_EVENT` | 1,024 | At `MAX_TAG_LEN` (255) the canonical blob is then 256 KiB — an eighth of the row cap, which is what keeps the payload figure above safe. Measured cost: exactly one `event_tag` row per tag. 16× the `MIN_SUPPORTED_TAGS_PER_EVENT` floor |
| `MAX_METADATA_LEN` | 524,288 (512 KiB) | Added at #92 (ADR-0043's `MetadataLen`; ADR-0093). Carved from the documented row cap read as the smaller 2,000,000 B, not from the deployed wall below (wi-f97418): `data` 1,048,576 + `tags` blob 262,145 (`1 + 1,024 × 256`) + `event_type` 255 + `metadata` 524,288 = 1,835,264 B, leaving 164,736 B for the fixed-width columns and the record header. ADR-0043 sets no floor |
| `MAX_EVENTS_PER_BATCH` | 1,024 | Not a parameter cap: one `INSERT` per event and one per tag, each its own statement. The bound is that the batch runs inside **one turn with nothing awaited between rows**, which is what makes the compensating discard exact — so it is a statement count, measured at 2,055 for 1,024 events. 8× the `MIN_SUPPORTED_EVENTS_PER_BATCH` floor |

CF-40 requires only that a declared value is accepted and one more refused; it
does not require the declaration to be the physical maximum, and an unstable exact
maximum is how a green run becomes a flaky one. These are **stated ceilings**, and
saying so is part of the declaration rather than an apology for it.

**Where this needs re-running.** Two events invalidate the table above and both
are loud rather than silent, because `append_reports_exceeded_store_limits` fails
in one direction or the other: a schema change in `durable-object-write-path`'s
file (a wider column, a different tag storage, a different batch rendering), or a
`workerd`-class runner becoming available — which would turn phase A from *not
found* into a real number, and is the one measurement this host genuinely cannot
supply.

## Phase A on `workerd` (phase 17, lane L6a)

The runner arrived. `harness/workerd` runs phase A inside a real Durable Object
(`src/probe.rs`, the `/probe` route), locally under `workerd` and on a deployed
object through the `workerd` CI job. Each axis is bisected and the refusal above
the largest accepted size is quoted verbatim, so the table names *which* limit
refused rather than trusting the axis's label. Transcripts:
[`results/run-workerd-local-2026-10-01.txt`](results/run-workerd-local-2026-10-01.txt);
the deployed leg's are
[`results/run-workerd-deployed-2026-10-02.txt`](results/run-workerd-deployed-2026-10-02.txt) and, after L6b, [`…-2026-10-06.txt`](results/run-workerd-deployed-2026-10-06.txt).

| Axis | Deployed Durable Object | `workerd` 1.20260815.1 | `workerd` 1.20261001.1 | The shim: SQLite's defaults, with the first four set to `workerd`'s since L6b |
| --- | --- | --- | --- | --- |
| compound `SELECT` terms | **5** | **5** | **5** | 5 (was 500) |
| bound parameters | **100** | **100** | **100** | 100 (was 32,766) |
| statement length | **100,000** B | **100,000** B | **100,000** B | 100,000 B (was 1,000,000,000 B) |
| expression depth (`1+1+…` terms) | **100** | **100** | **100** | 100 (was 1,000) |
| one row's payload | **8,388,637 B** | 2,199,995 B | 8,388,637 B | 1,000,000,000 B (M2A found no wall ≤ 8 MiB) |
| adapter: query items, one tag each | **5**; after L6b, no wall to 1,024 | **5**; after L6b, no wall to 1,024 | **5** | unbounded: chunked at 5 since L6b, 400 before (`tests/wide_query_ceiling.rs`) |
| adapter: append-condition items | **5**; after L6b, no wall to 1,024 | **5**; after L6b, no wall to 1,024 | **5** | unbounded: chunked at 5 since L6b, 400 before |
| adapter: tags in one query item | **45**; after L6b, no wall to 1,024 | **45**; after L6b, no wall to 1,024 | **45** | not measured |
| adapter: max-length (255 B) tags in one query item | after L6b: **32,514** | after L6b: **8,527** | not measured | not measured |
| `json_each` elements in one parameter | no wall to 100,000 | no wall to 100,000 | not measured | not measured |

**The finding.** The first four are `sqlite3_limit`s `workerd` sets on every
database it opens, and they are the same on both releases. Each is far below
SQLite's defaults, which are what this adapter's partition constants were set
against: `MAX_QUERY_ARMS_PER_STATEMENT` was 400 against a wall of 5, and
`MAX_QUERY_PARAMETERS_PER_STATEMENT` was 30,000 against a wall of 100. So **the
adapter at L6a evaluated at most five query items** on a real Durable Object, against
VT-23's floor of 128, and at most 45 tags in one item before the `AND … IN`
chain exceeded the expression depth. The conformance rule
`store_evaluates_a_query_at_the_guaranteed_minimum_item_count` failed under
`workerd` for exactly this reason, and it was the only rule that did.

**The row wall moved between two `workerd` releases**, from about 2.2 MB to
8 MiB + 29 B. The deployed object settles it at **8,388,637 B (8 MiB + 29)**: the
platform enforces the newer limit, not the 2 MB its documentation states, so the
older local runner under-reports it. CF-40's metadata ceiling (17b) was to be
carved from it; the owner chose the documented 2 MB instead (wi-f97418), so the
ceiling is the table's 512 KiB row above (ADR-0093). The wall still leaves
`MAX_EVENT_DATA_LEN`'s 1 MiB with more room than its derivation assumed.
([`results/run-workerd-deployed-2026-10-02.txt`](results/run-workerd-deployed-2026-10-02.txt),
CI run 36966608470.)

**Lane L6b changed the rendering so an item binds a constant number of
parameters, and set the two constants from this table**
([ADR-0079](../../.kb/decisions/0079-a-query-item-binds-a-constant-number-of-parameters.md)).
An item's tags and its types each travel as one JSON array, unpacked by
`json_each(?)`, so an arm binds 0 to 3 parameters and its text does not grow with
its width. `MAX_QUERY_ARMS_PER_STATEMENT` is 5, the compound wall exactly, and
`MAX_QUERY_PARAMETERS_PER_STATEMENT` is 90, under the 100-parameter wall less the
read wrapper's 5. The shim now opens its database with the first four limits in
the table, so the gate refuses what `workerd` refuses. What can still refuse one
item is the length of one JSON parameter, `SQLITE_LIMIT_LENGTH`: 8,527 tags of
255 bytes under `workerd` 1.20260815.1 (`string or blob too big`,
[`results/run-workerd-local-2026-10-05.txt`](results/run-workerd-local-2026-10-05.txt)).
On a deployed object, whose row wall puts its length limit at 8,388,637 B, the
same arithmetic predicted about 32,500; the deployed leg measured **32,514**
(CI run 37419423991, [`results/run-workerd-deployed-2026-10-06.txt`](results/run-workerd-deployed-2026-10-06.txt)).

## Phase A for ingest (#108 part E3)

`CloudflareIngestStore` runs each `ingest` call inside one
`ctx.storage.transactionSync`, and its 1,024-event ceiling per call was the
declared policy, measured for `append`'s statement count and not for ingest's
(about two statements and the tags per foreign row, inside one transaction).
The adapter refuses a call over 1,024 events before any SQL, so an attempt
through it can only rediscover that declaration at the top; what was open is
below it. `harness/workerd` now measures it through the published constructor,
`namespaced_from_object_state`, over a real object's state: the runner
(`ingest-ceiling.mjs`) bisects one shape at a time, one object per attempt,
because a call near the top can trap or reset the object instead of answering.
Local transcript:
[`results/run-workerd-local-2026-10-31-ingest.txt`](results/run-workerd-local-2026-10-31-ingest.txt).
The deployed leg's (`deployed-ingest.mjs`, record-only) is copied from the
`workerd` CI job's log by hand, as the wall files above were:
[`results/run-workerd-deployed-2026-10-31-ingest.txt`](results/run-workerd-deployed-2026-10-31-ingest.txt)
(CI run 41173513607, commit `f0b426fd`, PR #354).

| Shape (per event) | Searched to | `workerd` 1.20260815.1 | Round trip at the boundary | Deployed Durable Object, 2026-10-31 | Deployed Durable Object, 2026-11-01 |
| --- | --- | --- | --- | --- | --- |
| minimal: 8 B, 1 tag | 1,025 | **1,024**; 1,025 refused by the adapter, `class=Split` | 69 ms | **1,024**; 1,025 refused by the adapter, `class=Split`; 251 ms | **1,024**; 1,025 refused by the adapter, `class=Split`; 394 ms |
| max-tags: 8 B, 1,024 tags | 1,025 | **1,024**; 1,025 refused by the adapter, `class=Split` | 11,536 ms | **1,016**; above it `[500] Durable Object storage operation exceeded timeout which caused object to be reset`; 26,022 ms at 1,016 (#356) | **757**; above it `[500] Durable Object exceeded its CPU time limit and was reset.`; 17,616 ms at 757 (#356) |
| max-data: 1 MiB, 1 tag | 256 | no wall to **256** (256 MiB in one call) | 1,069 ms | no wall to **256**; 1,881 ms | no wall to **256**; 6,684 ms |

**The finding.** On local `workerd` the runtime commits every call the adapter
accepts at the two count-bound shapes, up to the declared 1,024 events, and the
call above is the adapter's own refusal. The plan expected `max-data` to stop
well below 1,024 events; locally it does not stop below the 256 searched, so
the product of the per-event ceilings (1,024 × 1 MiB = 1 GiB) is not refuted
here, only unbounded by this search. What the local leg cannot see is the
deployed isolate's 128 MiB memory limit and its CPU limit: the `max-tags` call
at 1,024 events (1,048,576 tag rows) took 11.5 s locally. The deployed leg is
where either wall would show; a measured wall below 1,024 is recorded and
raised as a follow-up (a per-call byte ceiling is a published-API question,
SY-18), never answered by lowering `Ceilings::DECLARED` (D-E3-4).

**The deployed leg shows one.** `minimal` and `max-data` match the local leg.
`max-tags` does not: a call of 1,024 events of 1,024 tags each runs past the
object's storage-operation timeout and the object is reset; 1,016 is the
largest call it commits, at about 26 s. That is a time wall, not a memory one,
and it sits eight events below the declared ceiling. It is recorded here and
filed as #356 for the owner, and `Ceilings::DECLARED` is unchanged. Because a
reset is not an answer from the adapter, the call fails with no class at all;
whether the store should refuse such a call before it starts is #356's
question.

**Not all of an attempt's cost is the runtime's.** The harness builds the
batch inside the same isolate before it calls `ingest`: at 1,024 events the
`max-tags` shape is about a million owned `Tag` strings (1,024 per event, each
event owning its own), roughly 40 MB on the harness side, where the `max-data`
shape shares one 1 MiB buffer across every event. So a deployed `max-tags`
wall, in memory or in CPU, cannot be attributed wholly to the runtime or to
the adapter; part of it is this instrument's own allocation.

**The declared tags-per-call ceiling.** The 2026-11-01 column is
[`results/run-workerd-deployed-2026-11-01-ingest.txt`](results/run-workerd-deployed-2026-11-01-ingest.txt)
(CI run 41326218022, job 124906829260, PR #365), taken after the harness stopped
owning a copy of every tag name, so that wall is the runtime's rather than partly
the instrument's. It is lower, and on a different limit: 757 events of 1,024 tags
(775,168 tag rows) reset the object on CPU time, where 1,016 had reset it on
storage time. A wall that moves 1.34 times between two runs and changes which
limit it is cannot be declared at its measured position, so ADR-0100 declared
**524,288 tags per call** (512 such events), 1.48 times below the lower wall, as
`StoreLimit::TagsPerBatch`. That number did not hold: on 2026-11-01 (PR #371, job
124961271831) the strict deployed conformance leg's `append` of 512 events of
1,024 tags reset the object, `storage operation exceeded timeout`, after passing
once on #367's run ([`results/run-workerd-deployed-2026-11-01-append-reset.txt`](results/run-workerd-deployed-2026-11-01-append-reset.txt)). ADR-0100 now declares **262,144** (256 such events), half that wall.
The adapter refuses a call over it before any SQL, `class=Split`, so the
`max-tags` bisection finds 256 and the call above it is the adapter's own
refusal, on both legs. `Ceilings::DECLARED.events_per_batch`
stays at 1,024: a call of 1,024 minimal events lands in 394 ms, and only the tag
rows were ever the wall.

### F's D7 classes, by an identical retry

`impl Classify for CloudflareEventStoreError` assigns `SqlError::Thrown(_)` and
`SqlError::StorageLimitExceeded` the class `Stop` without parsing any message,
"until a workerd run shows which throws recur". A class answers one question,
**does the identical call fail again?**, so the census provokes each reachable
failure through the production store, retries the identical call on the same
object, and judges by the retry (`src/ingest/classes.rs`).

| Case | How it is staged | D7 arm | Local `workerd` 1.20260815.1 |
| --- | --- | --- | --- |
| `trigger-abort` | a `RAISE(ABORT)` trigger on the namespace's event table, armed on the first row | `Thrown → Stop` | **Holds**: `SQLITE_CONSTRAINT_TRIGGER`, and the retry fails identically (the countdown rolls back with the call) |
| `missing-schema` | a store over a namespace never migrated | `Thrown → Stop` | **Holds**: `no such table: census_store_meta`, on both calls |
| `storage-full` | `PRAGMA max_page_count` one page above the database's size | `StorageLimitExceeded → Stop`, and `STORAGE_LIMIT_MARKERS` | **Unreachable**: `PRAGMA max_page_count = 8: not authorized: SQLITE_AUTH` (and `PRAGMA page_count` is refused too) |

The deployed leg (the results file above) returns the same three verdicts,
with the same texts; its `storage-full` refusal reads `max_page_count = 9`.

**What this settles.** D7 stands. `Thrown → Stop` holds on the measurement for
both throws the runtime can be made to raise inside `transactionSync`; no
`Falsifies` verdict, so no message-marked `Transient` arm is called for.
`StorageLimitExceeded → Stop` stands on the argument (a full object does not
empty itself), because the object's authoriser refuses the PRAGMA that would
stage a full object, and the markers stay unmeasured. What would change D7, if
a later run shows it: a `Thrown` whose identical retry lands on the same object
(a message-marked `Transient` arm), a full object reported as `Thrown` (a
marker for its text), or a reset or timeout text on the deployed leg whose
retry lands. Each is a published-behaviour change in `happenstance-cloudflare`
and a change of its own (D-E3-1), not this experiment's.

D-E3-1 is answered for the two reset throws the deployed leg later recorded,
the storage-operation timeout and the CPU limit (#356, #369): `Split`, to a
caller holding a stub to the object, stated in `happenstance-cloudflare`'s
README and labelled by the harness (`harness/workerd/platform-miss.mjs`,
`objectReset`). D7 and the adapter's `Classify` do not change, because a reset
kills the store with the object and the adapter never sees it.

### A backup and a restore at the size of a real log

Run once on 2 January 2027 on a deployed object, with the library at `v1.0.0-rc.1` (#805,
[Actions run 53245880582](https://github.com/Wet-Ink-Corporation/happenstance/actions/runs/53245880582)).
[`harness/workerd/backup-run/`](../../harness/workerd/backup-run/README.md) is the instrument, and
[`results/backup-run-deployed-2027-01-02.md`](results/backup-run-deployed-2027-01-02.md) the result. The entries
beside it are copied from the job's log, and the table is made from them by the run's own `report`. The same library
and harness then ran on local `workerd`, in a 4-core cloud container:
[`results/backup-run-local-2027-01-02.jsonl`](results/backup-run-local-2027-01-02.jsonl).

| | Deployed | Local `workerd` |
| --- | --- | --- |
| Full export, 232,000 events, 40.5 MB | 5.0 s with no pause, 5.2 s with 1 ms | 2.2 s with no pause, 2.7 s with 1 ms |
| One save, nothing else going on | median 60 ms, longest 84 ms | median 6 ms, longest 10 ms |
| Saves during the export, no pause | median 215 ms, longest 316 ms | median 25 ms, longest 424 ms |
| Saves during the export, 1 ms pause | median 97 ms, longest 180 ms | median 10 ms, longest 134 ms |
| Restore, 234,000 events | reset on CPU time after 167,000, then finished in 21.7 s | 8.5 s |
| Comparing the restored object with the files | 13.6 s | 1.6 s |

**What it shows.** Nothing was lost, doubled or changed, by the library's comparison and by the runner's own list. A
whole export fits in one request. A whole restore of this log does not fit in the default 30 seconds of CPU, which
local `workerd` does not enforce. `Restore` carried on from what had landed, as it says it does.

**What follows from it.** Starting again is not a way to restore any log in the default limit, because each start
compares what landed before it writes. If the comparison's 13.6 seconds were all CPU, 30 seconds would compare about
500,000 events and then write none. That is an estimate from one run, with the upload in it, so the guide says to
raise `limits.cpu_ms` and does not say at what length starting again stops working.

**What it does not show.** One deployed run, one object, small events. In "no pause" the file left as it was written, and the
waits for the network let saves in, so a loop that keeps the file in memory holds them up for longer.

### Saves during a projection replay

[`replay-saves.mjs`](replay-saves.mjs) replays 100,000 small events with `run_projection` and sends saves to the same
object meanwhile (#806). Run on local `workerd` only, in a 4-core cloud container on 2 January 2027, twice over:
[`results/replay-saves-local-2027-01-02.jsonl`](results/replay-saves-local-2027-01-02.jsonl). Both rounds, with 500
events to a commit:

| `apply` sleeps 1 ms every | Replay | Median save | Longest save |
| --- | --- | --- | --- |
| never | 0.8 s, 0.9 s | waited for the whole replay | waited for the whole replay |
| 5,000 events | 0.9 s, 0.9 s | 85 ms, 87 ms | 123 ms, 135 ms |
| 1,000 events | 1.2 s, 1.3 s | 20 ms, 20 ms | 40 ms, 59 ms |
| 500 events | 1.5 s, 1.6 s | 16 ms, 16 ms | 26 ms, 32 ms |
| 250 events | 2.2 s, 2.3 s | 11 ms, 12 ms | 49 ms, 28 ms |
| 100 events | 3.8 s, 4.4 s | 9 ms, 10 ms | 16 ms, 20 ms |
| no replay going on | | 7 ms, 8 ms | 20 ms, 11 ms |

Committing 100 or 5,000 events at a time instead of 500 made no clear difference. The projection is one upsert an
event, so a heavier one needs to sleep more often. The guide's 500 is a judgement from this table, not a limit.
