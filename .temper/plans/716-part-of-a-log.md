# A device that holds part of a log, on SQLite (#716)

**Goal.** An example that feeds a slice store from a hub, both on `happenstance-sqlite`, with a device
syncing the slice store. It shows an access boundary and a recent window, checks a push before it lands,
and measures the storage a slice store costs. The guide section and the recommendation use it.

**Non-goals.** A scope on the sync port. Any change to a published API: `Slice` and the push check stay in
the example (ADR-0129, and the issue's *Door*).

## Placement

`examples/two-devices-one-seat/src/part_of_a_log/`, a public module of that package, run by
`examples/part-of-a-log.rs` in it and tested by `tests/part_of_a_log.rs`. The package already has every
dependency. Three alternatives lost. A crate of its own under `examples/` needs a line in `CLAUDE.md`. An
example in `happenstance-sqlite` needs manifest switches on its target. Both are changes only the owner
approves, and neither buys a reader anything. Modules mounted by `#[path]` break ARC-06.

## Shape

- `slice.rs`: `Slice<H> { hub: H, tag, since }`, by value because a `SqliteEventStore` is a handle.
  Implements the bare `WriteGroupStore` and `IngestStore` where `H` does, so a Durable Object hub fits.
- `push_check.rs`: `Checked<S> { store: S, tag }`, an `IngestStore` in front of the slice store that refuses
  a push with an event outside the slice. Class `Park`, so the device goes on pulling.
- `budget.rs`: the events, a device's decision, and the hub's rule `WithinBudget` (`Adjudicate`).
- `world.rs`: `SliceStore`, `Till` and the edges. `Door`, an `Exchange` the hub can close.
- `measure.rs`: bytes in the hub's file and in one slice's.
- `story.rs`: tells it.

## Test list

1. A device holds every write in the slice and nothing else, with the hub's identities. Fails on a slice
   that splits a write, or passes one with an event outside.
2. A decision that missed hidden history is reversed, and the device hears. Fails if the hub's rule reads
   the slice and not the hub.
3. A reversal tagged outside the slice never reaches the device (the trap the guide warns of).
4. A push outside the slice is refused, nothing of it lands, the device goes on pulling. Fails on a slice
   store served without `Checked`.
5. A recent window leaves out what came before it, and gets what comes after.
6. When access ends the edge stops, and the file keeps what it had.
7. Syncing again judges nothing twice. Fails on a rule that counts an event the hub already holds.
8. A slice store gets its whole half of a log many pages long.
9. A push that claims to be the hub's is refused. Without the check the hub's edge stops (SY-38).
10. Writes pushed together are judged in order.

## Human decisions

None needed to build it. The recommendation on the published API goes on the issue for the owner.

## Progress

The tests were written with the code, so each was checked by breaking the code instead. Passing a write
with one event inside, skipping the tag check, skipping the identity check, and counting what the hub
already holds each failed the test named for it (`UnheldOwnIdentity` from the hub's edge for the third).
The first version of test 7 passed with the last of these, because ingest drops the answer to a write it
skips. It was rewritten so that the repeat and a new write share a batch.

After the review of 2027-01-01, these were written first and seen to fail on the code as reviewed:

- `a_till_may_write_nothing_but_the_shops_spending`: `note: Running`, where a parked push was expected.
- `the_rule_passes_over_events_that_are_not_its_own`: `Feed(Adjudicate(NotAnAmount))`.
- `a_decision_at_the_hub_counts_every_area`: `Ok(SequencePosition(2))`, 130 of 100 spent.
- `a_failure_while_the_push_is_parked_is_still_reported`: `NeverSettled` after 240 seconds. It now takes
  15, which is the adapter's busy timeout: the test holds the write lock for one whole attempt.

Two more cover code that was right and untested, so each was checked against broken code.
`a_guard_that_names_hidden_history_does_not_travel` fails when every guard is passed on, and
`a_slice_reads_on_past_pages_that_hold_nothing_of_its_own` when the view stops at an empty page.

After the second review, two more were seen to fail first:

- `a_till_may_write_nothing_but_the_shops_spending`, with an amount of 101 added: `over: Running`.
- `a_huge_entry_and_its_reversal_leave_the_total_alone`: `Ok(SequencePosition(4))`, because both sums
  stayed at `u64::MAX` and the total was 0. The sums are `u128` now.

The check does not tie an event to the device that wrote it. That needs a server that knows each
device's store id, so the page and `Checked` name the gap and how to close it.
