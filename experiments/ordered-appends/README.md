# What ordered appends cost

[ADR-0121](../../.kb/decisions/0121-postgres-allocation-is-ordered-and-guards-take-keyed-locks.md)
fixes two defects in `happenstance-postgres` (#570, #571) by making every writer
draw its positions after its transaction id, and by taking a lock per tag or event
type for an append condition. It sets a bar: at 64 writers that share nothing,
throughput must stay at or above **0.8** of what shipped. This measures it, through
`append`, against the published `0.8.0`.

## Result

The bar is met. An append of one event without a condition costs the same as
before, with 64 writers or alone. With conditions on separate tags the store is
about four times faster, because `0.8.0` ran those `SERIALIZABLE`, whose conflicts
are found by index page, so writers with nothing in common kept aborting each other
and some gave up as `Busy`. With one tag for all, every writer waits in one line,
at about 0.9 of `0.8.0`, and none is refused.

A batch of ten is at about 0.85. Its positions must be consecutive, so a draw that
another writer cut into is made again alone. Making every draw of several alone
from the start was measured too, and was at 0.75.

**A batch with 40 tags runs at about half of `0.8.0` with 64 such writers.** It
needs more locks than half of a stock server's `max_locks_per_transaction`, so it
waits for every other writer instead. Alone it costs what it did. The documentation
says so, and raising that setting moves the limit.

A lone append with a condition is a little slower, whatever the table says. Its
condition is planned on every call. The recorded run shows 4.27 because `0.8.0` was
erratic in that case, from 0.78 to 4.88. An earlier run of the same case, steady at
2226 appends a second for `0.8.0`, gave 0.83.

The numbers are in [`results/throughput.md`](results/throughput.md).

## Neon

`happenstance-neon` meets the bar too: 0.98 for one event with a tag of its own, 0.96
for ten. With conditions it is faster than on Postgres, because `0.8.0` sent those as
a `SERIALIZABLE` batch and some of them ran out of retries.
[`results/neon-throughput.md`](results/neon-throughput.md) has the numbers and says how
they were taken, which is not through this program.

## Conditions

- PostgreSQL 16.16, stock settings but `max_connections=300`; `fsync` and
  `synchronous_commit` on. 4 CPUs, shared by the server and the client, Linux VM.
- One binary holds both releases, built `--release`. Each case gets a new schema a
  side. Runs of 2 s alternate, five a side, and which goes first alternates too.
  The ratio is the median of the five pairs.
- One event an append unless the case says more, 128 bytes, one tag. The condition names that tag and an
  event type nobody writes, so it always holds and is still a conflict to a lock.

These are ratios on one small machine. The absolute rates are not a claim.

## Run it

```console
HAPPENSTANCE_POSTGRES_URL=postgres://postgres@127.0.0.1:5432/postgres \
    cargo run --release > results/throughput.md
```

It drops and creates two schemas, `ordered_appends_shipped` and
`ordered_appends_ordered`. It takes about three minutes.
