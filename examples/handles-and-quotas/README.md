# handles-and-quotas

Users claim unique handles. A name has one owner, an owner holds as many as
their plan allows, and a request that arrives twice is applied once.

It shows three rules checked by one append condition, with no aggregate to put
them in: the boundary is a query over events. The how-to
[Retry a command](../../docs/retry-a-command.md) explains the third rule.

```console
cargo run -p handles-and-quotas
```

It prints the path of the SQLite file it writes, in your temporary directory.
