# #728: the browser store as one end of a sync

## Goal

`BrowserEventStore` implements `happenstance-sync`'s `IngestStore` and `WriteGroupStore`, so an
application in a browser can sync its log. `BrowserProjectionStore` already keeps the watermark.

## Constraints and non-goals

- A `sync` feature, off by default. The crate stays unpublished.
- The file format is `happenstance-sqlite`'s and does not change.
- No test in a real browser and no deleting of files: both are #764.
- Nothing is added to the sync contract or to a testkit.

## Design

- One ingest is one transaction inside one `poll`, as an append is. `Rows`, `stamp` and
  `check_limits` are shared with `append`.
- A call where nothing was new rolls back, because a skipped insert uses up a position.
- An origin position past `i64` is refused. Clamping it would make two events one.
- `Reentered` is `Transient`: the call it met has returned by the next attempt. The exception is a
  panic, after which every store answers it until the worker starts again.
- A full disk and an I/O error are `Transient`, damage is `Stop`, and a position that can never be
  stored is `Park`.

## Tests

The ingest, write-group, restore and watermark families on the host and on `wasm32`; one test that
syncs a log with a peer over a reload; unit tests for what the families do not reach.

## Progress

The families were mounted with the code, so there is no red run from before it. The independent
review asked for the tests below. Each fails with the change named beside it, run 2027-01-01 in a
throwaway copy with all eight changes in place:

| Test | Change | Failure |
|---|---|---|
| `a_call_with_nothing_new_uses_up_no_position` | commit, not roll back | `left: 3, right: 2` |
| `an_origin_position_too_large_for_sqlite_is_refused_with_its_whole_call` | clamp to `i64::MAX` | `Ok(Ingested { appended: 2, skipped: 1, .. })` |
| `a_position_below_the_first_is_refused_and_not_written` | no check on a landed position | `Ok(Ingested { appended: 1, .. })` |
| `a_guard_is_kept_on_the_first_row_alone` | the guard on every row | `left: 3, right: 1` |
| `an_ingest_that_meets_a_lock_says_to_try_again` | a lock is `Store` | `Err(Store(Sqlite(.. DatabaseBusy ..)))` |
| `ingest_waits_for_nothing` | an `.await` before the write | `an ingest can now be cancelled` |
| `a_page_counts_its_guards_too` | count the events alone | `10 groups` |
| `an_event_below_the_first_position_stops_the_read` | no `check_lowest` | the page reads |

The third is a fix as well as a test: the store wrote such an event before.
