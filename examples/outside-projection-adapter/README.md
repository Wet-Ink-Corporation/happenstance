# outside-projection-adapter

A projection store for someone else's storage, written from the published
documentation alone. It has no program to run; its tests are the point.

It shows what an adapter author writes: the store and its test hooks in the
library, a fixture and one macro call in `tests/`, and a manifest that forwards
the `conformance` feature.

```console
cargo test -p outside-projection-adapter --all-features
```

If you are writing an adapter, copy this layout and read
[`happenstance-testkit`](../../crates/happenstance-testkit) first.
