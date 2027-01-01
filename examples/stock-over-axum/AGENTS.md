# stock-over-axum

## Purpose

A web service small enough to read in one sitting: two commands and a query in
axum, on Postgres, with each error turned into a status code. It leaves out
retried requests and read models, and the README says where those are shown.

## Layer

An example, `publish = false`: a library with the whole service and a thin binary
that connects it to Postgres. Only `src/main.rs` names a store.

## Allowed dependencies

`happenstance`, `happenstance-postgres` (binary only), `axum` (`http1`, `json`,
`tokio`), `serde`, `thiserror`, `anyhow` (binary only), `tokio`. The owner
approved `axum` for this crate. Adding any other is an owner decision.

## Public surface

`router(store)`, over any `SendEventStore` that threads can share. The routes and
status codes in the tables of `src/lib.rs` and `README.md` are the other half of
the surface: change all three together.

## Error types

`Failure`, private, with one variant for each thing a caller can do: change the
request (`409`), ask again (`503`), or nothing (`500`). It is a type of this crate
because Rust lets axum's `IntoResponse` be implemented only for one. `OutOfStock`
is the domain's refusal.

## Invariants

- Both commands go through `happenstance::commit`, so the append carries a
  condition over what the decision read, and two requests for the last one cannot
  both succeed.
- Retries are bounded (`ATTEMPTS`). Running out is a `503`.
- A `500` tells the caller only that it happened. The cause goes to stderr.
- A bad product code or quantity is refused by the types in a handler's
  signature, before the handler runs.
- The bound is `SendEventStore` and not `EventStore`, because axum moves a request
  between threads.

## Test strategy

`tests/over_http.rs` serves `router` on a real socket over the in-memory store,
because the gate has no Postgres. A failing store and a busy one are written there
to reach the `500` and the `503`. Nothing automatic runs `main.rs` against a
database.

## Do not

- Name Postgres in `src/lib.rs`.
- Put a store's error text in a response.
- Grow it into a framework. Another subject is another example.

## Decisions

#625. The owner approved the example and `axum` on 2026-12-31.
