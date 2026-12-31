# #557: back an event log up to a file, and restore it

Goal: export a log's write groups to a file format of its own, and restore a chain of
such files into an empty store with every identity, recorded time and guard kept.
Decided by the owner on 2026-12-31: a compact binary file. Design:
https://claude.ai/artifact/WEJeCs3q5R8qPZSPQ8K26m

Placement: `happenstance_sync::backup`, behind a feature `backup` (it adds `sha2`), over the
ports `WriteGroupStore + IngestStore`, so each of the four adapters gets it with no code of its own.

Invariants
- Version 1 is permanent. The layout is written by hand (no serde derive), stated in the
  module docs, and held by a golden file every later build must restore.
- Nothing is written until every file's checksum was checked. `Chain` takes `BackupFile`s,
  and only `BackupCheck::finish` and an `Export` make one, so a `Restore` can't skip it.
- The check needs constant memory: it hashes, holding back the trailer, and buffers no record.
- The target must hold a prefix of the backup. A new store holds the empty prefix; an
  interrupted restore, run again, a longer one; anything else is refused before a write.
- After an error or a dropped future a `Restore` refuses to go on: continuing would skip a group.

Tests (each must be able to fail)
- round trip, with foreign events, guards, metadata, no metadata, pre-1970 times
- every single-byte flip and every cut of a small file is refused, target untouched
- chain: missing, repeated, swapped, other store, not from the beginning
- incremental: appended between two exports, no gap and no overlap; nothing new gives an empty file
- interrupted restore run again; a target with other events; a target missing events (check only)
- a re-minted source is refused as a continuation; bytes that changed since the check
- the golden file of version 1 restores, and the encoder still writes it byte for byte
- SQLite to SQLite in `harness/sync-round-trip`; one Durable Object to another under local workerd in CI

Not in the file: identities of removed events (the ports don't expose them), encryption,
compression, local positions of a group's later events.

## Progress

Each check was broken on purpose in a scratch copy, and the named test failed:

- checksum not compared: `a_change_to_any_one_byte_is_refused`
- a file's predecessor not checked: `a_chain_with_a_file_missing_repeated_swapped_or_foreign_is_refused`
- a failed restore allowed to go on, or the target's log not compared: `a_store_with_other_events_is_refused_and_left_as_it_was`
- skipped events ignored: `an_event_the_store_removed_is_reported_not_left_out_in_silence`
- an incremental export starting from the beginning: the tests never ended
- the identity not read again at the end: `a_store_that_was_re_minted_cannot_continue_its_old_chain`
- a failed page read ending the export: `an_export_call_made_again_leaves_nothing_out_and_repeats_nothing`

Found in review, red before the fix: comparing a store that still holds a
guard with a boundary answered `StoreDiffers { write: 1 }`
(`a_guard_with_a_boundary_is_kept_in_the_file_and_not_by_the_target`).

Restored into a live PostgreSQL 16 locally. CI runs that case and Neon's.
