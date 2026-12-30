# Keeping Postgres positions in order, and guards honest, without a store-wide lock

[ADR-0121](../../.kb/decisions/0121-postgres-allocation-is-ordered-and-guards-take-keyed-locks.md)
fixes two defects in `happenstance-postgres` and `happenstance-neon`: a reader can step past an
event that lands later (#570), and a guarded append can succeed against an event committed before
it (#571). It made acceptance conditional on this measurement (#584).

**The short answer.** The design the record first proposed is correct and too slow: 0.37 of the
shipped plain-append rate at 64 writers, where 0.8 was the bar. A second design is correct and
clears it, at 1.30. It orders positions without a lock and does the whole append in one server
call. Its cost is one workload: many writers guarding the same tag at once run at about 0.11 of
the shipped rate at 32 writers. The shipped rate there includes appends that broke their guard.

This directory is a reproducible experiment. It is not a crate, not in the workspace, and not a
gate step.

## What was measured, on what

| | |
|---|---|
| Server | PostgreSQL 16.16, not the 17 the live tests use; stock settings except `shared_buffers` 1 GB, `max_wal_size` 8 GB, `max_connections` 200 |
| Durability | `fsync`, `synchronous_commit` and `full_page_writes` all on |
| Host | 4 virtual CPUs, shared by the server and `pgbench` |
| Client | `pgbench`, prepared statements, over a unix socket |
| Schema | the crate's own migrations, applied unchanged |
| Data | 10,000 events and a fresh `VACUUM ANALYZE` before each run |

Three workloads, at 1, 8, 32 and 64 writers, 8 seconds a run:

- `uncond`: plain appends, each to its own tag.
- `cond`: read the tag, then append if nothing new carries it. Each writer has its own tags.
- `same`: the same, with every writer on one tag.

A shipped run sits before and after every candidate run, and each ratio is taken against the mean
of the two. Tables give the median of three rounds. The `shipped` rows in the ratio files compare
neighbouring shipped runs with each other, so they are the drift.

## The arms

| Arm | Order | Guard | Round trips for a plain append |
|---|---|---|---|
| `shipped` | none that holds | `SERIALIZABLE` | 4 |
| `a` | position and transaction id drawn together, under one lock (option A) | `SERIALIZABLE` | 4 |
| `ad` | as `a` | keyed advisory locks (option D) | more than 4 |
| `nd` | as `ad`, with no exception block. It leaks the lock on error, so it is a bound and not a candidate | keyed locks | more than 4 |
| `xd` | lock-free, below | keyed locks | 7 |
| **`z`** | **lock-free** | **keyed locks** | **1** |
| `v`, `w` | variants of `z` that lost, below | keyed locks | 1 |
| `s1` | the shipped append folded into one statement. Unsafe; it separates the round trips saved from the mechanism's cost | none | 1 |

### How the lock-free order works

A writer takes its transaction id, **then** draws its position, **then** inserts inside a
subtransaction. The subtransaction's id is newer than the draw, and Postgres stores it on the row
as `xmin`.

Take a row at position `p` whose `xmin` is older than every running transaction. Any writer that
drew a position below `p` took its first id before its own draw, which came before `p`'s, which
came before that `xmin`. So that writer has finished too, and nothing can appear below `p` any
more. The reader's frontier is the highest such row, and it reads everything up to it.

Nothing waits for anything. An abandoned draw is a gap, and one transaction may draw as often as
it likes, which option A could not allow.

## Results

### Throughput

Ratio to the shipped arm. 1.0 is parity.

| Workload | Arm | 1 writer | 8 | 32 | 64 |
|---|---|---:|---:|---:|---:|
| Plain appends | first proposal (`ad`) | 0.75 | 0.61 | 0.45 | **0.37** |
| | recommended (`z`) | 1.61 | 0.92 | 1.34 | **1.30** |
| Guards on different tags | `ad` | 0.79 | 4.5 | 31 | 31 |
| | `z` | 0.96 | 4.3 | 50 | 50 |
| Guards all on one tag | `ad` | 0.73 | 0.17 | 0.12 | 0.09 |
| | `z` | 0.86 | 0.16 | 0.11 | 0.09 |

In events a second, `z` made 21,799 plain appends at 64 writers. On one tag it made 46, where the
shipped arm made 546.

`s1` says where `z`'s speed comes from. Folding the shipped append into one call gives 1.79 at 64
writers, and `z` gives 1.30. So the mechanism costs about a quarter, and one call pays for it.

### Correctness under load

Eight seconds on one tag, with guarded and plain writers mixed and a reader following the log.
*Lost* is an event that appeared below a position the reader had already passed. *Bypassed* is a
guarded append that committed above an event its guard forbade.

| Arm | Writers | Events | Lost | Bypassed |
|---|---:|---:|---:|---:|
| `shipped` | 8 | 35,750 | 1,229 | 9,539 |
| `shipped` | 64 | 18,403 | 2,363 | 740 |
| `a` | 8 / 64 | 13,851 / 14,881 | 0 / 0 | 3,575 / 284 |
| `ad` | 8 / 64 | 4,077 / 2,773 | 0 / 0 | 0 / 0 |
| `z` | 8 / 32 / 64 | 3,811 / 3,952 / 5,731 | 0 / 0 / 0 | 0 / 0 / 0 |

Fewer events land in the correct arms because this run is the one-tag case.

### One interleaving at a time

[`results/fixed.txt`](results/fixed.txt) holds the interleavings the record argues about, run on
real sessions. All pass. Three set rules for an implementation:

- **A bare `UPDATE` of a row the same transaction wrote breaks the order.** It puts the
  transaction's *first* id back on the row. The Postgres ingest does exactly this today
  (`write_group::stamp`), so that statement has to run in a subtransaction as well. The check shows
  the loss without one and no loss with one.
- The function refuses to run a guard under `REPEATABLE READ` or higher, because the guard's
  snapshot could then be older than its lock.
- Rows frozen by `VACUUM` stay readable.

## What was tried and lost

- **`a` and `ad`.** The lock around the allocation is the cost. Dropping its exception block
  (`nd`) did not help.
- **`xd`.** The lock is gone, but seven round trips leave it at about 0.64 everywhere.
- **`w`**, for the same-tag case: a guard first waits in shared mode and looks, so that stale
  waiters leave together. It was slower than `z` at both 8 and 32 writers.
- **`v`**: the guard as JSON data, so that Postgres keeps one plan. About the same as `z` on the
  same tag and slower for one writer (0.79 against 0.98 in one round), so the guard stays SQL text.
- **Calling the frontier as a function.** The planner cannot see inside it. Written into the
  query as a subquery, it brought one-writer guarded appends from 0.71 of shipped to about parity.
  The committed `cond-z.sql` has the subquery.

`v` and `w` have one round of throughput each, so their numbers are not in the table.

## What this does not show

- **Neon.** One call should help it more, since each of its round trips crosses a network. That
  needs its live endpoint, and is measured with its own fix (#587).
- **A network between client and server.** On a socket a round trip costs almost nothing, so
  these numbers understate the gain for `z`.
- **Batches, ingest, or more than one tag per event.** Each append here is one event with one tag.
- **Retry policy.** `pgbench` retries at once with no backoff. Real clients would queue less on
  one tag.
- **Long transactions.** Any open transaction on the server that holds an id still holds the
  reader back, as it does today, and the frontier query then walks back over the waiting rows.
- **Transaction ids.** Each append uses two, so a busy store reaches its freeze vacuum in half
  the appends.

## Run it

```console
bash run.sh start          # a throwaway cluster on port 55433
bash all.sh                # shipped, a, ad: about 45 minutes
bash alternatives.sh       # xd, nd: about 20 minutes
bash one-call.sh           # z, s1: about 25 minutes
bash run.sh fixed          # the interleavings, a few seconds
bash run.sh stop           # deletes the cluster
```

Postgres logs every failed `SERIALIZABLE` transaction, and that log filled a disk
once; the runs it spoiled were repeated. Part of round 3 of `alternatives.sh` shared the machine with a
`cargo test`; its shipped runs did too.
