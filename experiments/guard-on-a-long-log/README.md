# What an append condition costs on a long log

[#604](https://github.com/wet-ink-corporation/happenstance/issues/604) asked what the
guard of a conditional append costs on Postgres when the log is long and the tag is
rare. `happenstance-postgres` and `happenstance-neon` render the same query, so this
measures both.

## Result

On 1,000,000 events, best of five, in milliseconds:

| The condition names | One `max(position)` | The newest events, then an index |
|---|---:|---:|
| a common tag | 0.11 | 0.36 |
| a tag on one event in 1,000 | 0.29 | 0.34 |
| a tag on one event, the 1,000th | **278.43** | 0.36 |
| a tag no event carries | **274.12** | 0.37 |
| the same, after the 500,000th event | **110.92** | 0.62 |
| the same, ten events from the end | 0.10 | 0.15 |
| a type, with a tag no event carries | 0.16 | 0.68 |
| two common tags, never together | **270.30** | 1.24 |
| a common tag no longer used (200,000 events) | **217.33** | 29.49 |
| a tag on every event but the newest 2,000 | 0.53 | **232.99** |
| the same, after the 990,000th event | 0.72 | 2.88 |
| a common type | 0.06 | 0.20 |
| a common type no longer used (20,000 events) | **113.59** | 5.54 |
| every event | 0.05 | 0.21 |

The left column is what `0.8.0` sent. Postgres answers `max(position)` by walking the
primary key backwards to the first row that matches. That is right for a common tag,
and reads the whole log for one that is absent. It grows with the log, and the append
holds its locks meanwhile. An absent tag is the ordinary case, not a corner: a
condition that matches nothing is what lets an append through.

The right column is what the adapters send now. It reads the newest 1,024 events, which
answers a tag still in use, and asks an index only when none of them matches.

**What it costs.** A condition that was already fast is about a quarter of a
millisecond slower, or half when it names a type and a tag. One kind can be far slower
than it was: a tag or type that very many events carry, but none of the newest 1,024.
The index then hands over every match, where the walk stopped at the first. A bulk
import of another type is enough to cause it. Where that is slower than before, the
condition is violated, so the append is refused. We took that trade because the slow case
it replaces is the append that goes through.

The index does not know positions, so it hands over the matches before `after` too, unless
`after` is near enough to the end for the planner to walk from there. An append that goes
through past 500,000 such matches took 193 ms before, and 78 and 209 ms in two runs after.
That case is not in this script.

**No new index.** `event_tags_idx` and `event_type_idx` already answer the second half.
The planner did not use the first of them because it assumed matches are spread evenly
through the log.

## Also looked at, and left alone

`event_tags_idx` keeps recent rows in a pending list (`fastupdate`), which every lookup
reads. With autovacuum off, a lookup took 1.6 ms at 20,000 pending rows and 2.4 ms at
30,000. `gin_pending_list_limit`, 4 MB on a stock server, bounds it. Turning the list off
made a single-row insert about 20 microseconds slower. Those runs are not in this script.

## Round trips

The issue counted about six round trips an append on Postgres. Since #586 an append is
one statement, and so one, with a condition or without, once a connection has prepared
it. A database whose default isolation level is above `READ COMMITTED` pays two more.
`an_append_is_one_round_trip` in
`happenstance-postgres` counts them on the wire, against `SELECT 1`. The pool's own checks
come on top: `sqlx` pings a connection as it is taken and again as it is returned, unless
`test_before_acquire(false)` drops the first.

## Conditions

PostgreSQL 16.16 on a 4 CPU Linux VM, stock settings, the log in memory. Planning is
included, because the append function plans a guard on every call. The absolute figures
are this machine's.

## Run it

```console
psql "$URL" -qX -f guard.sql > results/guard.txt
```

It takes about twenty seconds, and creates and drops a schema of its own.
