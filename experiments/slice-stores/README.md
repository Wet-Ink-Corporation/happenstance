# Holding part of a log, with the sync contract as it is

For [ADR-0129](../../.kb/decisions/0129-part-of-a-log-is-a-slice-store.md), accepted for #567. Not a
crate in the workspace, and not a gate step. Run it with `cargo test`.

The hub keeps the whole log. For each part that someone may hold, it also keeps a *slice store*: an
ordinary store, fed from the hub by an ordinary `Edge`. `src/lib.rs` is the only new code, about 100
lines: `Slice`, which reads the hub's writes through one tag. A device syncs the whole of the slice
store and knows nothing of the hub.

`tests/slice.rs` runs one account with two areas, `shop` and `payroll`, and one spending rule across
both. A device may hold `shop` only.

| Question | Answer | Test |
| --- | --- | --- |
| Does the device get the slice and nothing else? | Yes, with the hub's own event identities. A write with an event outside the slice is left out whole | `a_device_holds_every_write_in_the_slice_and_nothing_else` |
| What if a decision needed events it can't see? | It lands on the device, the hub's rule reverses it over the whole log, and the reversal comes back | `a_decision_that_missed_hidden_history_is_reversed_and_the_device_hears` |
| Can that reversal go missing? | Yes, if its tags put it outside the slice. Nothing reports it | `an_answer_tagged_outside_the_slice_never_reaches_the_device` |
| Does a guard leak what it looked at? | Not through `Slice`, which drops a guard that names anything outside | `a_guard_that_names_hidden_history_does_not_travel` |
| Is "recent only" the same mechanism? | Yes, a slice that starts at a later position | `a_recent_window_is_a_slice_that_starts_late` |
| What if the slice changes? | It is a new store. The device's edge stops with `StopCause::Incarnation` and mixes nothing | `a_changed_slice_stops_the_device_instead_of_mixing` |
| Why not serve the filtered view directly and skip the copy? | When the view widens, the device misses what lies below its token, and `is_synced` says yes | `serving_the_view_directly_loses_events_when_it_widens` |

## What this does not show

- It runs on the in-memory store, in one process. No real adapter and no network took part.
- Nothing here measured time or storage. A slice store costs a second copy of its events.
- Nothing stops a device pushing an event outside its slice. Ingest never refuses (SY-1), so whatever
  receives the push has to check it first.
- An origin position is the hub's own, so gaps in the numbers tell a device that other events exist.
