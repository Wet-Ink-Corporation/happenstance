# What reading a log in pages costs

[#601](https://github.com/wet-ink-corporation/happenstance/issues/601) had
`happenstance-postgres` hold one transaction, and `happenstance-neon` one response, for as
long as a read took. Both now ask for a page at a time, each its own statement. This
measures what the repeated statements cost, and whether a page deep in the log costs
more than the first.

## Result

1,000,000 events, read to the end, in milliseconds:

| The query names | Events found | One statement | In pages of 1,024 | Pages | Slowest page |
|---|---:|---:|---:|---:|---:|
| every event | 1,000,000 | 450 | 1,906 | 977 | 2.6 |
| a tag on one event in 4 | 250,000 | 359 | 746 | 245 | 3.6 |
| a tag on one event in 20 | 50,000 | 87 | 346 | 49 | 10.1 |
| a tag on one event in 1,000 | 1,000 | 2 | 3 | 1 | 2.7 |
| a type on one event in 10 | 100,000 | 110 | 325 | 98 | 4.4 |
| two tags, one event in 20 | 50,000 | 91 | 344 | 49 | 7.6 |
| a tag no event carries | 0 | 0 | 0 | 1 | 0.2 |

A replay costs the server two to four times the work: about 2 ms a page to read, sort
and add up the bytes of 1,024 events. No page passed 11 ms, so a replay grows with the
events it finds.

These times are the server's alone. The loop runs inside the database and nothing is
sent, so a round trip a page comes on top.

## Conditions

PostgreSQL 16.16 on a 4 CPU Linux VM, stock settings, the log in memory, one run. The
absolute figures are this machine's. The left column reads the same columns without the
cursor `0.8.0` opened. The first page's search for the newest settled event is left out,
because it does not grow with the log.

## Run it

```console
psql "$URL" -qX -f replay.sql > results/replay.txt
```

It takes about fifteen seconds, and creates and drops a schema of its own.
