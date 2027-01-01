# Scenario 2: a broken page fails the gate, by name, and the fix recovers

For [#190](https://github.com/Wet-Ink-Corporation/happenstance/issues/190). Scenario 2
asks for two things to be seen: that the gate fails when a page in the guide is
wrong and says which page, and that it passes again when the page is put right.

Both were seen on 1 January 2027. This is a run made ahead of the closeout. The
fifteen-row ledger ([#189](https://github.com/Wet-Ink-Corporation/happenstance/issues/189))
is to be taken on the closeout's own tree, so its two rows for this scenario have to
be seen again there. This page says how, and what to expect.

| Half | Run | Result | What it named |
| --- | --- | --- | --- |
| **Failed by name** | 09:47:06 to 09:54:18 UTC | exit 1 | `docs/first-encounter.md`, line 67 |
| **Recovered** | 09:58:32 to 10:12:05 UTC | exit 0, "all checks passed" | the same page, now passing |

**The tree:** a fresh clone, checked out at `1f1f1362716a5a9ad774b66e1448e0c40b7f1fb7`
on `main`. **The command,** both times: `cargo xtask ci`. **The compiler:** rustc 1.97.1.

## The break

One word of the first program on `docs/first-encounter.md`. A reader who copied it
would get a compile error.

```diff
-    let store = MemoryEventStore::new();
+    let store = MemoryEventStore::open();
```

## The failing half

The end of the run, as written, from the failure on:

```text
---- xtask/src/../../docs/first-encounter.md - narrative::first_encounter (line 61) stdout ----
error[E0599]: no associated function or constant named `open` found for struct `MemoryEventStore` in the current scope
   --> xtask/src/../../docs/first-encounter.md:67:35
    |
 67 |     let store = MemoryEventStore::open();
    |                                   ^^^^ associated function or constant not found in `MemoryEventStore`
    |
note: if you're trying to build a new `MemoryEventStore` consider using one of the following associated functions:
      MemoryEventStore::new
      MemoryEventStore::with_store_id
      MemoryEventStore::with_events
      MemoryEventStore::restore
   --> crates/happenstance-core/src/memory.rs:96:5
    |
 96 |       pub fn new() -> Self {
    |       ^^^^^^^^^^^^^^^^^^^^
...
106 |       pub fn with_store_id(store_id: StoreId) -> Self {
    |       ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
...
124 |       pub fn with_events(events: impl IntoIterator<Item = Event>) -> Self {
    |       ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
...
179 | /     pub fn restore(
180 | |         store_id: StoreId,
181 | |         events: impl IntoIterator<Item = SequencedEvent>,
182 | |     ) -> Result<Self, InvalidSnapshot> {
    | |______________________________________^

error: aborting due to 1 previous error

For more information about this error, try `rustc --explain E0599`.
Couldn't compile the test.

failures:
    xtask/src/../../docs/first-encounter.md - narrative::first_encounter (line 61)

test result: FAILED. 270 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 8.33s

error: doctest failed, to rerun pass `-p xtask --doc`

xtask failed: tests failed with exit status: 101
exit 1
exit 1
```

Two things in it differ from what the scenario's plan expected:

- **The full gate stops before its narrative steps.** The step called `tests` runs the
  guide's programs too, and it comes first. The run never reached the steps
  `the narrative tree's examples compile` and `every narrative page is checked`, so
  their own messages were not seen.
- **The page is named by its path from the harness**,
  `xtask/src/../../docs/first-encounter.md`, and not as `docs/first-encounter.md`. The
  line number, 67, is the page's own.

## The recovered half

The edit was undone with `git checkout docs/first-encounter.md`, and
`git status --porcelain` printed nothing. The same command then ran to the end. The
page's three programs, from the same step:

```text
test xtask/src/../../docs/first-encounter.md - narrative::first_encounter (line 117) ... ok
test xtask/src/../../docs/first-encounter.md - narrative::first_encounter (line 172) ... ok
test xtask/src/../../docs/first-encounter.md - narrative::first_encounter (line 61) ... ok
```

The run then passed the two narrative steps, which the first had not reached, and ended:

```text
all checks passed
```

## The break was never committed

It was made in the clone, which was used for nothing else. After both runs the clone
was still at `1f1f1362`, with no stash and a clean tree. The branch that brings this
record in changes this file alone.
