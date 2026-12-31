# telemetry-across-codecs

Devices report temperatures. An upgrade then changes both the encoding, from
JSON to postcard, and the event's shape, from whole degrees to thousandths. Old
and new events stay side by side in one log.

It shows one fold reading both without branching on either: the encoding is
named in each event's metadata, and the old shape is converted in
`DomainEvent::decode`. The old event type stays in `EVENT_TYPES` for good,
because taking it out makes every fold silently lose its history.

```console
cargo run -p telemetry-across-codecs
```

It prints the path of the SQLite file it writes, in your temporary directory.
