# two-devices-one-seat

Two devices sell the last seat while both are offline. When the signal returns
their sales reach a central store, which finds itself one seat over and refunds
the later one.

It shows sync end to end: no sale is refused on arrival, the rule is kept by an
ordinary append afterwards, and three SQLite files end with the same log and the
same read model.

```console
cargo run -p two-devices-one-seat
```

It prints the directory it writes to. The devices reach central through a
function call, not a network. The how-to is
[Sync a device](../../docs/sync-a-device.md), and [`src/overview.md`](src/overview.md)
walks through the story.

## A device that holds only part of a log

The package has a second, smaller program. A hub keeps a whole log and feeds
part of it to a store of its own, which a device syncs. It shows who may see
what, a recent window, and a hub that reverses a decision the device could not
judge.

```console
cargo run -p two-devices-one-seat --example part-of-a-log
```

The how-to is [Let a device hold only part of a log](../../docs/hold-part-of-a-log.md).
