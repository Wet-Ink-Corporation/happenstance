# Does a long replay hold up saves? (#806)

**Goal.** Measure it on local `workerd`. If it does, say so in the guide and show the fix, with a test that fails
without it.

**Constraints.** No change to the Durable Object store's SQL or schema, and nothing touches the running soak (#559).
No new public item: `Projection::apply` is `async`, so an application can already pause inside it.

**Shape.** Harness only: `harness/workerd/src/object/replaying.rs`, routes `/replay/{seed,run,save,total}`. A
projection that adds up deposits and, when told to, sleeps before every `n`th event. `happenstance` becomes a
dependency of the harness, which is never published.

**Tests** (`harness/workerd/test/projection.test.ts`, so CI runs them in the step it has)

- [x] with no pause, a save sent during a replay finishes after it
- [x] with a pause, the save finishes first, and a second run picks it up
- [x] two paused replays that overlap are wrong, which is why the guide asks for a flag; with the flag they are right
- [x] a reset during a paused replay loses rows for good, unless it takes the flag too (from review)
- [x] a run that fails gives the flag back (from review)

**Open to a human.** Whether `run_projection` should later take a bound or a pause itself (#806 stays additive).

## Progress

- Characterisation, not red first: each test pairs the behaviour with and without the pause or the flag, so each shows
  its own failure. The first run held: a save sent during an unpaused replay finished after it.
- Measured with `experiments/durable-object-limits/replay-saves.mjs`.
- `fetch` in `object.rs` reached 101 lines, so its `/probe` arm became a method.
