# #561 and #492: application metadata, and a public encoder

- Goal: who acted and what caused it, through the typed layer; and an event built outside a command
  that reads back like one written by it.
- API (additive): `commit_with_metadata`, `Delivered::{metadata, with_metadata}`,
  `DecisionModel::apply_delivered` (provided), `encode_event`, and
  `testing::Given::event_with_metadata` (added in review).
- Format: none new. The bytes go after the codec tag, where ADR-0021's frame already left room.
- Not built, for the owner: a library type for actor, correlation and cause. Its encoding would be a
  stored format, so it is one-way. An application's own type covers the need until then.
- Tests: `event_metadata.rs` in the crate's `tests/`. Red: it did not compile, none of the names
  existed.
