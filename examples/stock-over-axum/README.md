# stock-over-axum

A small stock service in [axum](https://docs.rs/axum), on Postgres: two commands,
one query, and each error turned into a status code.

```console
DATABASE_URL=postgres://user:password@localhost/scratch cargo run -p stock-over-axum
curl -i localhost:3000/stock/teapot/received --json '{"quantity": 5}'
curl -i localhost:3000/stock/teapot/sold --json '{"quantity": 6}'
curl -i localhost:3000/stock/teapot
```

The second request answers `409` and writes nothing, because there are only five.
Two requests for the last teapot can't both succeed, however many copies of the
service you run.

| What happened | Status |
|---|---|
| The command was written | `201` |
| Your own rule refused it | `409` |
| Other writers got there first five times | `503`, and asking again may work |
| The store failed, or an event could not be read | `500`, with the cause on stderr only |

[`src/lib.rs`](src/lib.rs) is the whole service, and it works with any store whose
futures are `Send`. Only [`src/main.rs`](src/main.rs) names Postgres. The tests run
the same service in memory, so they need no database.

Before you copy it:

- **A request sent twice is applied twice.** Give each one an id and check for it in
  the decision: [Retry a command](../../docs/retry-a-command.md) shows how.
- **On Postgres, a query just after a command can miss it** while any other
  transaction on that server is still writing.
  [Choose a store](../../docs/choose-a-store.md) says why.
- **The query reads every event of one product.** For lists and searches, keep a
  read model, as the
  [Postgres walkthrough](../../crates/happenstance-postgres/examples/walkthrough.rs)
  does.
