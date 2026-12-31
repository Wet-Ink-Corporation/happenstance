# #553, #554: what a Durable Object read and append guard bill for

## Goal

`happenstance-cloudflare` bills by rows read. A read must cost what it returns, not the square
of it (#553). An append guard with an `after` must cost what landed since it, not every event its
query ever matched (#554).

## Constraints and non-goals

- No public API, schema, file format or sync change. Those go to Ryan first.
- The code in #553 is a pointer, not a patch: it is forward only, and it puts the limit inside
  the `STAMPED` filter, which ends a read early over a failed batch's rows.
- A guard with no `after` considers the whole history by definition. Its cost does not move.
- `event_store.rs` keeps its line numbers up to 1342, because the specification and the decision
  records cite lines there.
- Everything stays within `workerd`'s walls: 5 compound terms, 100 parameters, 100 kB of SQL.

## Design

- `query_sql::chunks` takes `after: Option<i64>`. Each arm carries `position > ?`, and the
  partition prices the extra parameter. `None` leaves the text as it was.
- `query_sql/page.rs` renders one page: `position IN (<arm> UNION … ORDER BY position LIMIT ?)`,
  with the window and `STAMPED` inside every arm. `Query::all` walks `event` directly.
- A several-tag item picks its sparsest tag by probing 16 rows ahead in each, because this schema
  has no `tag_cardinality` table and adding one would be a format change.
- A query of several items, one of which must search for its rows (a tag with a type, or several
  tags), is read in strides that double while they come up short. Merging needs the next row of
  every arm, so without this an arm that matches nothing searches to the end of the log on every
  page, and the read is quadratic again. The independent review found this.
- Each type is limited on its own, because `event_type IN (…)` is not in position order.

## Tests, and what each one fails on

- `harness/workerd/test/read-cost.test.ts`: rows read under `workerd`, over a log and over one
  four times as long. 23 of the first 26 cells fail on the old statements; the other
  three are controls. The `barren` reads, added after, fail without the strides.
- `event_store/tests/paging.rs`: a paged read, and a guard, against the in-memory matcher, over a
  log with failed batches' rows in it. The issue's own sketch fails the first, and passes the
  conformance suite 101 of 101.
- `query_sql.rs`, `query_sql/page/tests.rs`: every arm of an anchored guard carries the boundary;
  the partition prices what an arm binds; a page's statements fit the walls.

## Test expectations changed

- `wrapper_tests`' binding count asserted the shape that was the defect. It now asserts the page
  window and the rendered statement.
- `every_page_statement_carries_the_ceiling_bound` recognises the new statement text. It asserts
  the same thing.
- `a_statement_of_the_widest_chunk_is_accepted_here` goes through the store, not a copied string.

## Measured under local `workerd`, rows read

| | before | after |
| --- | --- | --- |
| every event, log of 20,000 | 3,174,977 | 20,001 |
| one tag, log of 20,000 | 6,315,134 | 80,002 |
| a rare tag with a common one, log of 20,000 | 40,086 | 197 |
| a rare type, 20 events | 63 | 122 |
| 115,000 events of one type, log of 230,000 | 206,952,354 (22.4 s) | 690,901 (0.93 s) |
| guard ten events behind a head at 230,000 | 690,002 (53 ms) | 32 (5 ms) |

## Decisions needed

The three changed test expectations above are for Ryan to confirm in the pull request.
So is the documented meaning of `planned_statement_count`: the statements to ask a query once, where
it said the statements in one page. Its signature and its values do not change.
