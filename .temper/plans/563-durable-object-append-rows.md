# #563: fewer statements for a Durable Object append

- Goal: an append's rows in few statements. Same rows, positions, schema and errors.
- Shape: the first `event` row by `AUTOINCREMENT` and `RETURNING`; the rest at explicit following
  positions, at most 24 rows and about 1 MiB of payload a statement. Tags as one JSON parameter.
- Tests: `harness/workerd/test/write-cost.test.ts`; host tests in `event_rows.rs` and `tag_rows.rs`.
- Red: "130 at one tag an event: expected 578 to be 130".
- Measured, 25 appends of 1,024 events with two tags, local `workerd`, three runs each:
  before 1,059, 1,032, 980 ms (3,074 statements); after 413, 408, 414 ms (47 statements).
- Review found the first tag statement re-read an event's JSON for every tag: 256 events of 1,024
  tags took 7.0 s against 2.9 s before. A materialised CTE reads it once: 0.93 s, for one more row
  read an event.
- Lost: a flat JSON element per event (475 to 539 ms, 9,261 rows read); batching the
  tags alone (1,027 statements, about a tenth faster).
