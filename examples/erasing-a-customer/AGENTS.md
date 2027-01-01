# erasing-a-customer

## Purpose

The example behind `docs/erase-personal-data.md`. Each customer's details are
encrypted under a key of their own, and destroying the key erases them from every
copy of an add-only log. It does not show where to keep keys: `KeyRing` is in
memory, and the README says not to copy that.

## Layer

An example binary, `publish = false`. Inside: `keys` knows nothing of events;
`domain` seals with it; `view` opens with it; `main` tells the story and holds
`destroy_erased_keys`, which reads the requests back out of the log.

## Allowed dependencies

`happenstance`, `happenstance-sqlite` (`projection-store`), `rusqlite`, `ring`,
`serde`, `serde_json`, `thiserror`, `anyhow`, `tokio` (`macros`, `rt`). `ring` is
approved for this crate alone. Adding any other is an owner decision.

## Public surface

None. What it prints is the surface: `tests/runs.rs` reads it, and
`docs/erase-personal-data.md` describes the same steps.

## Error types

- `KeyError`: why a value could not be sealed or opened. A destroyed key is not an
  error when opening. It is the answer `Opened::Erased`.
- `Refusal`: why a command was refused.
- `ViewError`: why the view stopped.
- `anyhow` everywhere else, because this is a program and not a library.

## Invariants

- The request is appended first and the key destroyed second, by reading the
  requests from the log. A program that stops between the two finishes the job
  when it next starts.
- A lost key and a destroyed key are different. Destroying leaves a marker; a key
  with no marker is an error and stops the view, so damage to the key store never
  looks like an erasure.
- A destroyed key is never replaced: nothing new is sealed for that customer.
- The customer's id is checked with the encrypted bytes, so one customer's details
  cannot be passed off as another's.
- Nothing personal is in a tag, an event type or an id, because those are not
  encrypted. Orders still count after an erasure.

## Test strategy

Unit tests in `keys.rs` and `domain.rs` hold the rules above. `tests/runs.rs`
runs the program and reads its transcript: the log replays, an old backup shows
nobody, and a lost key stops the view.

## Do not

- Add an encryption helper to a published crate (#562 left that out on purpose).
- Return `Erased` for a key that is merely missing.
- Print a name or an address after the erasure, except to show that it is gone.

## Decisions

`.temper/plans/562-erase-personal-data.md`. The owner approved `ring` in this
unpublished example on 2026-12-31.
