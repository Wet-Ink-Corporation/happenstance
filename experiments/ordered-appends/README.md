# What ordered appends cost

[ADR-0121](../../.kb/decisions/0121-postgres-allocation-is-ordered-and-guards-take-keyed-locks.md)
fixes two defects in `happenstance-postgres` (#570, #571) by making every writer
draw its positions after its transaction id, and by taking a lock per tag or event
type for an append condition. It sets a bar: at 64 writers that share nothing,
throughput must stay at or above **0.8** of what shipped. This measures it, through
`append`, against the published `0.8.0`.

## Result

The bar is met. An append without a condition costs the same as before, with 64
writers or alone. With conditions on separate tags the store is almost four times
faster, because `0.8.0` ran those `SERIALIZABLE`, whose conflicts are found by
index page, so writers with nothing in common kept aborting each other and some
gave up as `Busy`. With one tag for all, every writer waits in one line, at about
0.86 of `0.8.0`, and none is refused.

A lone append with a condition is at 0.83. Its condition is planned on every call.

The numbers are in [`results/throughput.md`](results/throughput.md).

## Conditions

- PostgreSQL 16.16, stock settings but `max_connections=300`; `fsync` and
  `synchronous_commit` on. 4 CPUs, shared by the server and the client, Linux VM.
- One binary holds both releases, built `--release`. Each case gets a new schema a
  side. Runs of 2 s alternate, five a side, and which goes first alternates too.
  The ratio is the median of the five pairs.
- One event an append, 128 bytes, one tag. The condition names that tag and an
  event type nobody writes, so it always holds and is still a conflict to a lock.

These are ratios on one small machine. The absolute rates are not a claim.

## Run it

```console
HAPPENSTANCE_POSTGRES_URL=postgres://postgres@127.0.0.1:5432/postgres \
    cargo run --release > results/throughput.md
```

It drops and creates two schemas, `ordered_appends_shipped` and
`ordered_appends_ordered`. It takes about two minutes.
