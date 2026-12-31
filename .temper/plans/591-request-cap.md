# 591: a group of heavily tagged events fits a Durable Object's request cap

Goal: `ENVELOPE_ALLOWANCE` admits every group a SQLite device can hold at the
default limits (128 events, 128 tags of 255 bytes), without putting the object
near its 128 MB.

Placement: the constant stays in `sync_http.rs`; the measurement is a harness
module, `harness/workerd/src/push_memory.rs`, beside `pull_memory.rs`.

Tests, red first:
- a push of 128 events at 128 tags of 255 bytes, one group, under the default
  limits: 413 today, 200 after
- the same push's memory growth stays under a measured bound
- the allowance covers that group, by arithmetic, in the crate's own test

Risk: more memory a request. Bound it by the measured multiple.

Revised after review: 8 MiB let a body of one-byte tags take 142 MB, so the
allowance is 5 MiB and that body is a test. `tags_split.rs` asserted that its
push was over `/sync/`'s body cap. It no longer is, so the test now asserts what
still keeps it off that mount, its event count.
