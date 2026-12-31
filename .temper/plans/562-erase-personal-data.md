# #562: erase one person from an add-only log

**Goal.** A guide page and a running example: encrypt per customer, destroy the key, replay the log.
**Non-goals.** Key storage, redacting tags (ADR-0028), a helper in a published crate.

## Decisions
- `ring = "0.17"` in one unpublished example. Approved by the owner on 2026-12-31.
- `KeyRing` is in memory. Each key is `Live` or `Destroyed`; a destroyed key leaves a marker, so "erased" and
  "lost" are different answers. Lost is an error and stops the view.
- An event holds `Sealed` bytes, with the customer's id as associated data. Decoding needs no key; the view opens it.
- Erasing appends `CustomerErased` first. Keys are then destroyed by reading those events, so a crash between
  the two is repaired by running it again.

## Placement
`examples/erasing-a-customer`: `keys.rs`, `domain.rs`, `view.rs`, `main.rs`. No published crate changes.

## Test list
- a sealed value opens for its customer, and for nobody else
- a destroyed key answers `Erased`, and no new key can take its place
- a missing key is an error
- the transcript: name gone, order count and total unchanged, replay and old backup agree
- the transcript: a lost key stops the view
