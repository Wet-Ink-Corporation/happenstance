# A power cut under a synced device

What `happenstance-sqlite` does to a replicating device that loses power, and what
`synchronous = FULL` costs. The evidence for
[ADR-0122](../../.kb/decisions/0122-a-replicating-sqlite-store-syncs-every-commit.md) and
half of [#572](https://github.com/Wet-Ink-Corporation/happenstance/issues/572).

Run `./run.sh` as root on Linux. It takes a few seconds after the build. It is not a gate step.

## The power cut

The device's file is on a loopback ext4 image. The device appends `LostTail`, pushes it to a
hub, and is held there with its connection open while the script copies the image's backing
file. Bytes SQLite wrote but did not sync are in the mounted file system's page cache, so the
copy does not have them. The device then starts again on the copy, appends `AfterRestart` and
syncs.

| `synchronous` | device after | hub after | edge says |
| --- | --- | --- | --- |
| `NORMAL` | `Base@1 AfterRestart@2` | `Base@1 LostTail@2` | synced |
| `FULL` | `Base@1 LostTail@2 AfterRestart@3` | the same | synced |

`@n` is the origin position in the event's identity. Under `NORMAL` two events share one
identity, the hub never gets `AfterRestart`, and nothing reports it. `shipped` is
`SqliteEventStore::open`: it behaved as `NORMAL` before the change
([`power-cut-before.txt`](results/power-cut-before.txt)) and as `FULL` after it
([`power-cut.txt`](results/power-cut.txt)).

## The cost

One writer, 256-byte payloads, five rounds an arm, interleaved, on this host's virtual disk
([`append-cost.md`](results/append-cost.md)). Median per append:

| events in the append | `NORMAL` | `FULL` | added |
| ---: | ---: | ---: | ---: |
| 1 | 30 µs | 199 µs | 169 µs |
| 10 | 63 µs | 311 µs | 248 µs |
| 100 | 355 µs | 963 µs | 608 µs |

Four runs put the single-event `FULL` median between 174 and 248 µs.

What is added is mostly one sync of the log per append, however many events it carries, so the figure is
the disk's and not the adapter's. **This disk syncs fast.** A consumer SSD or a phone can take
milliseconds, and an append there costs about that much more. No such device was measured.

## What this does not show

- **macOS and iOS.** `fsync` there does not empty the drive's cache, so the adapter also sets
  `fullfsync` under `sync`. That is read from SQLite's source and its effect was not measured.
- **A drive that acknowledges a sync it has not done.** No setting helps.
- **A device that already lost its tail.** Its log and the hub's already disagree. That is the
  other half of #572.
