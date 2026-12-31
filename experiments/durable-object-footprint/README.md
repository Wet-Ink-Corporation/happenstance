# What one event costs on disk in a Durable Object

The question is #564's: how much storage the shipped schema takes for an event, and
which of its repetitions are worth removing. `footprint.py` fills SQLite files with
the shipped schema and with each candidate, then asks `dbstat` where the pages went.
It is not in the gate and holds no threshold.

```console
$ python3 footprint.py          # about a minute, standard library only
```

## The answer

**An event of 113 bytes and two tags takes about 350 bytes with short tags and about
470 with tags that carry a 128-bit id.** What is not payload is 230 to 390 bytes an
event, however large the payload is. Tags are most of the difference: each byte of a tag is
stored twice, once in `event` and once in `event_tag`.

**Decision: the schema stays as it is.** Each saving below is real, and none is worth
what it costs. All of them would also need a migration that rewrites every row of
every deployed object, and that is billed as rows written.

| Saving | Size | What it would cost | Decision |
|---|---|---|---|
| Tags only in `event_tag` | 8 to 19% smaller, then **1 to 7% larger** | `event_tag` is keyed by tag, so rebuilding one event's tags needs a second index by position. That index is bigger than the column it replaces. Every event read would also bill a row for each of its tags | keep |
| No event type on `event_tag` | 4 to 9% smaller | A query on a type and a tag would look up `event` for every row the tag matches. The column is there to avoid that (ADR-0022, ratified by ADR-0068) | keep |
| Origin store as a small integer | 2 to 9% smaller | A table of stores and a join on every read and every ingest probe | keep; the first to reopen if storage ever decides a deployment |
| No origin on events written locally | 4 to 15% smaller | The stamp is what makes a row an event: a batch that dies before it leaves rows no read returns (ES-18). A local event would also change identity when the store's own is re-minted | keep |

What would reopen this is a real object that nears the platform's storage limit for one
object, or whose storage bill outweighs its rows read and written.

## The run

Synthetic events, seeded, written one at a time in the adapter's own order: the row,
its tags, then the stamp. Two tags an event, eight event types, no metadata. The
origin index and the type index are the same size whatever the payload is. The `event`
figure moves in steps, because a page holds a whole number of rows: at 500 bytes of
data only five or six fit.

SQLite 3.55.0, 100,000 events of two tags, 4096-byte pages, bytes an event

### 113 bytes of data, 12 to 15-byte tags

| Variant | event | event_tag | origin index | type index | other | total | change |
|---|---|---|---|---|---|---|---|
| as shipped | 205 | 81 | 33 | 29 | 0 | 347 | +0% |
| no tags on event | 178 | 81 | 33 | 29 | 0 | 319 | -8% |
| no tags on event, index to rebuild them | 178 | 81 | 33 | 29 | 51 | 370 | +7% |
| no type on event_tag | 205 | 49 | 33 | 29 | 0 | 316 | -9% |
| origin store as a small integer | 193 | 81 | 14 | 29 | 0 | 316 | -9% |
| local events carry no origin | 187 | 81 | 0 | 29 | 0 | 296 | -15% |

### 113 bytes of data, 38 to 41-byte tags

| Variant | event | event_tag | origin index | type index | other | total | change |
|---|---|---|---|---|---|---|---|
| as shipped | 266 | 140 | 33 | 29 | 0 | 467 | +0% |
| no tags on event | 178 | 140 | 33 | 29 | 0 | 379 | -19% |
| no tags on event, index to rebuild them | 178 | 140 | 33 | 29 | 110 | 489 | +5% |
| no type on event_tag | 266 | 108 | 33 | 29 | 0 | 435 | -7% |
| origin store as a small integer | 244 | 140 | 14 | 29 | 0 | 427 | -9% |
| local events carry no origin | 242 | 140 | 0 | 29 | 0 | 411 | -12% |

### 500 bytes of data, 38 to 41-byte tags

| Variant | event | event_tag | origin index | type index | other | total | change |
|---|---|---|---|---|---|---|---|
| as shipped | 684 | 140 | 33 | 28 | 0 | 885 | +0% |
| no tags on event | 587 | 140 | 33 | 28 | 0 | 787 | -11% |
| no tags on event, index to rebuild them | 587 | 140 | 33 | 28 | 110 | 897 | +1% |
| no type on event_tag | 684 | 108 | 33 | 28 | 0 | 853 | -4% |
| origin store as a small integer | 684 | 140 | 14 | 28 | 0 | 867 | -2% |
| local events carry no origin | 684 | 140 | 0 | 28 | 0 | 853 | -4% |

### As the workerd test writes it

| Variant | event | event_tag | origin index | type index | other | total | change |
|---|---|---|---|---|---|---|---|
| as shipped | 184 | 48 | 31 | 21 | 0 | 284 | +0% |

## Checked against the adapter

`harness/workerd/test/footprint.test.ts` writes the last table's log through
`happenstance-cloudflare` itself on `workerd`, and reads the object's own
`databaseSize`: **284.6** bytes an event against the 284 above. Those events go in
batches of 1,024, which takes about 5% more than one at a time (272), because the stamp
at the end of a batch grows rows on pages that are already full.

The trial behind #564 reported the same split from an object of 252,535 events and
1.93 tags an event: 242 bytes of `event`, 91 of `event_tag`, 32 of origin index and 24
of type index.

## What this does not show

Nothing ran on a deployed object. Point-in-time recovery keeps its own history, which
`databaseSize` does not count. Deleted rows, metadata and the removal record are not
measured.
