# #666: a sync watermark reads every event in the log

## Goal

A watermark costs its origins, not its events, in the SQLite and Durable Object stores.

## Reproduced

`SELECT origin_store, max(origin_position) … GROUP BY origin_store` plans `SCAN event USING COVERING
INDEX`. For 8,000 events and three origins SQLite ran about 80,000 instructions. The Durable Object
store asked the same, on a platform that bills for each row.

## Design

- A recursive list of origins, each found by `min(origin_store)` above the last, and one
  `max(origin_position)` for each. Every step is a seek in `UNIQUE (origin_store, origin_position)`.
- Each `min` and `max` is a lone aggregate in its own subquery, which is the only form SQLite answers
  by a seek (#647).
- A log where almost every event has its own origin costs more than before: 2.3 times the
  instructions at 5,000 origins of one event. An origin is a device or a server, so its events are
  many and its peers are few.
- No signature, schema or answer changes.
- Postgres and Neon group the same way. They are not billed by row and hold no shared connection
  meanwhile, and both stores are being rebuilt for #586 and #587, so they are left alone here.

## Tests, and what each fails on

- `a_watermark_costs_its_origins_and_not_the_log` (SQLite): 800 ticks against a bound of 5 on the old
  statement. It also checks the answer for the lowest and highest identities there are.
- Both stores' `watermark_reads_the_origin_index_without_a_sort` now refuse a scan of an index as well
  as of the table. The old statement passes the old form. A scan of the statement's own list,
  `SCAN origin`, is allowed.
- `harness/workerd/test/read-cost.test.ts` bounds the rows a watermark bills for on the runtime: 6 rows,
  against 4,000 for a 4,000-event log on the old statement.
- The existing answer tests and the ingest conformance family are unchanged.
