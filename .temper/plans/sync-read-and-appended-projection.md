# Sync reads, and a projection beside an append (#803, #804)

**Goal.** Settle whether both can arrive after `1.0.0` without a breaking change, by building them. A prototype: the
owner decides the public API, so nothing merges on this plan.

**Shape.**
- `CloudflareEventStore::read_sync(&self, &Query, ReadOptions) -> impl FusedIterator<Item = Result<..>> + use<>`. The
  stream's `poll_next` body became a plain `fn advance`, and the iterator and the stream both call it. No SQL changed.
- `happenstance::project_appended(source, models, &mut projection, &codec, &events) -> Result<Appended, AppendedError>`.
  It is in the typed layer and generic over the ports, so neither crate gains a dependency. It drives the runner's own
  `bind_source`, `apply_one` and one `commit`, in one poll; a future that is not ready is `AppendedError::Waited`.

**Alternatives.**
- A `Vec` from `read_sync`: holds the whole result, and a caller who wants one can `collect`.
- `impl Iterator for SqlRowStream`: makes `.next()` ambiguous beside a stream extension trait.
- Catching the view up inside the save: unbounded, and it counts an event twice when a run of the same view waits in
  `apply` with that event in hand (`a_save_during_a_waiting_run_counts_nothing_twice` has it as a control).
- Building `Delivered` from the slice: a wrong slice then moves the checkpoint past an event nobody applied.
- The helper in `happenstance-cloudflare`: a new dependency from an adapter on the typed layer.

**Tests.** `read_sync`: equal to `read` over seven option sets; sees its own transaction; not its own later appends; a
failure is the last item. `project_appended`: equal to a run, and each refusal, in `tests/project_appended.rs`; rollback,
a waiting `apply` and a waiting run over the Durable Object store; both on real `workerd`, where the cost is metered.

**Human decisions.** All new public names, and whether `Behind` and `Rebuilding` are outcomes or errors. No new
third-party dependency. The `workerd` harness, which is not published, now depends on `happenstance`.

**Progress.** Tests were written after the code. Mutations run against them: committing under the projection's bare id
failed `a_second_call_applies_nothing` and `saves_leave_what_a_run_over_the_same_log_leaves`; missing one event in the
count failed `a_new_view_over_an_old_log_is_behind` and `a_view_that_missed_an_event_is_left_to_the_runner`.
The same miscount, with a wait
reported as `Behind`, failed `a_save_during_a_waiting_run_counts_nothing_twice` and two more over the Durable Object
store. A `read_sync` cut to three events failed two of its four tests. The review found two broken links and an untrue
sentence about sharing a view with a runner on a store with several threads; both are fixed.
`cargo semver-checks --release-type minor` against the published `1.0.0-rc.1`: 208 checks pass for each crate.

**Not done until the API is agreed.** `CHANGELOG.md`, the guide page, the example on `commit_sync`, a decision record.
