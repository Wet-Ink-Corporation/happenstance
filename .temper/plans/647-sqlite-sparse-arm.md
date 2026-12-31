# #647: a query of several items costs the square of its result on SQLite

## Goal

A whole read costs in line with the log, whatever the query.

## Reproduced, on `main` at `d0948512`

Instructions SQLite ran for a full read, in hundreds (the progress handler), at 8,000 and 32,000
events. Four times the log should be four times the work.

| Query, each beside an item that matches every event | 8,000 | 32,000 | growth | after, 32,000 |
| --- | --- | --- | --- | --- |
| a tag with a type that never meets it | 5,170 | 35,674 | 6.9x | 17,225 |
| two tags that never meet | 6,168 | 50,917 | 8.3x | 18,681 |
| two types | 7,969 | 69,368 | 8.7x | 23,265 |

The third is not in the issue. An item of several types has no index in position order, so SQLite
sorts every match it has left, on every page.

## Design

- `query_sql/strides.rs`: once a page has come back full, a query with such an item is read a
  stride at a time. A stride that comes up short is followed by one twice as long, and the next
  page starts from twice what this one covered.
- **The first page is not strided.** It pays for the whole window once, and a query answered in one
  page, which is what a decision model's usually is, still takes one plan.
- **A read with a limit is strided from its first page**, 1,024 positions at first. Its caller may be
  catching up in batches, and each batch is a new read whose first page is the one that pays
  (review finding F1).
- **The ends of the log are two subqueries.** `SELECT min(position), max(position)` looks like two
  seeks and is a scan: SQLite seeks only for a lone aggregate. Every read ran it once. Found by the
  test for the point above, on `Query::all()` read 500 at a time: 10,560 for 8,000 events and
  149,760 for 32,000.
- `fetch_page` fills a page across strides; `fetch_stride` is what it did before, for one window.
  The strides of a page share its byte budget, so `MAX_PAGE_BYTES_PER_STATEMENT` times
  `planned_statement_count` still bounds a page.
- No signature, schema or file format changes. `planned_statement_count` returns the same numbers;
  its documentation says it counts asking once, as the Durable Object store's does since #638.

## Tests, and what each fails on

- `a_whole_read_costs_in_line_with_the_log`: fails with strides off (35,674 against 5,170).
- `a_strided_read_answers_what_the_matcher_answers`: fails if a page is handed over at the end of a
  stride.
- `a_whole_read_costs…` also reads in batches: fails if a limited read's first page is not strided
  (4,640 against 33,920), and on the two-aggregate sample.
- `a_byte_cut_across_two_statements_loses_nothing`: fails if a page keeps rows past the statement
  that was cut.
- `the_strides_of_a_page_share_its_byte_budget`, `a_read_of_one_page_asks_once`, and the unit tests
  of the strides themselves.
- `rusqlite`'s `hooks` feature is on for this crate's tests only, to count instructions.

## Follow-up

The Durable Object store's strides start on the first page of every read. Only a read with a limit
needs that, for the same reasons.
