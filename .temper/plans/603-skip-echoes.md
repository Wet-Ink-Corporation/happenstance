# #603: do not push back what the far side sent

Design and options: `.kb/decisions/0130-an-edge-passes-over-what-its-peer-sent.md`. Owner approved 2026-12-31.

- `runner/echo.rs`: two generations of 8,192 ids for small groups, a separate set for oversized ones.
- `runner/run.rs`: `Page` drops the leading echoes, `Run::gather` passes over the ones in between.
- Red: with small groups not remembered (the 0.8.0 runner), `a_new_device_pushes_only_what_it_wrote` pushes 8, expected 1;
  `echoes_on_both_sides_of_a_local_event_are_passed_with_its_push` pushes 2, expected 1.
- Red, by breaking the finished code (these two came from a review, and no run before the fix was kept):
  with the grace given only to an edge without a token, `an_edge_resumed_with_a_late_token_reads_past_pages_it_holds`
  fails at `echoes.rs:282`, 3 events where 4 are expected; with diverged identities remembered,
  `a_diverged_identity_is_not_remembered` fails at `echo.rs:224`.
- Expectations changed with the behaviour: `directions.rs` hub-and-spoke (2 pushed to 1), and
  `pruned_replica.rs`'s control (whole log offered back to nothing offered).
