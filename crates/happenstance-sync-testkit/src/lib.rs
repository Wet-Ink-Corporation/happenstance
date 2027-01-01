//! The conformance suite for `happenstance-sync` peers, and for the stores
//! they ingest into.
//!
//! # Status: the peer, ingest, write-group, restore, watermark and convergence families
//!
//! Published since #108 part E, with `happenstance-sync`, and grown rule by rule
//! through phase 13, which ran it against the network peers. It is the bar a peer or ingest adapter must
//! clear before it is considered to exist, exactly as `happenstance-testkit` is
//! for a store, and an adapter outside this workspace mounts it the same way.
//! **Pin it exactly**: a new rule is a minor of this crate's number.
//!
//! Publishing settled the two questions this paragraph used to defer. Its
//! `version` is the workspace's, in lockstep until 1.0 — ADR-0066 §4 makes a
//! new rule a minor of *its* number, and lockstep keeps that true while the
//! workspace is `0.y`. And `happenstance-testkit`'s `RuleOutcome` is part of
//! this crate's public API, through every rule's signature.
//!
//! # Mounting it
//!
//! ```
//! # macro_rules! ignore { ($($t:tt)*) => {} }
//! # ignore! {
//! happenstance_sync_testkit::sync_peer_conformance!(
//!     happenstance_sync_testkit::MemorySyncFixture::new()
//! );
//! # }
//! ```
//!
//! The expression builds a [`SyncFixture`]: one isolated backing peer per
//! instance. It is evaluated **inside the generated module**, so a fixture type
//! defined beside the invocation is named `super::MyFixture`; the macro does not
//! glob-import its parent, because an unused glob would be a warning in every
//! crate that named its fixture by full path.
//!
//! # What is checked
//!
//! | Rule | Clause | What it rejects |
//! |---|---|---|
//! | [`ingest_never_rejects`](rules::ingest_never_rejects) | SY-1 | a peer that evaluates the travelling guard and refuses or drops a conflicting fact |
//! | [`compensation_is_atomic_with_the_losing_event`](rules::compensation_is_atomic_with_the_losing_event) | SY-2 | a peer that splits a losing event from the compensation that rode with it |
//! | [`event_id_order_is_identical_on_every_peer`](rules::event_id_order_is_identical_on_every_peer) | SY-23 | a peer that dedupes by the highest origin position it has seen, and so drops an origin's lower event that arrives late |
//! | [`peer_declares_its_own_limits`](rules::peer_declares_its_own_limits) | SY-18 | a peer whose declared limits admit an event its ingest then refuses, or that declares below VT-21's floor |
//! | [`peer_takes_a_batch_at_its_declared_limits`](rules::peer_takes_a_batch_at_its_declared_limits) | SY-18 | a peer that refuses a push its own batch limits admit: more events, or more bytes, than it really takes |
//! | [`push_envelope_preserves_group_boundaries`](rules::push_envelope_preserves_group_boundaries) | SY-30 | a peer that merges the groups of a page into one, or strips the guard a group was pushed with |
//! | [`every_refusal_states_its_class`](rules::every_refusal_states_its_class) | SY-36 | a peer whose errors all state one failure class, whatever the failure |
//! | [`refusal_is_never_condition_derived`](rules::refusal_is_never_condition_derived) | SY-33 | a peer whose refusal of a push appears, vanishes or changes class with what it holds: a "duplicate" or "conflict" refusal |
//! | [`nothing_waiting_means_the_next_pull_is_empty`](rules::nothing_waiting_means_the_next_pull_is_empty) | SY-37 | a peer that says nothing is waiting when its page ran out, not its log |
//! | [`ack_never_confirms_a_non_durable_event`](rules::ack_never_confirms_a_non_durable_event) | SY-31 | a peer that confirms an event before it is durable |
//! | [`round_trip_preserves_the_whole_log`](rules::round_trip_preserves_the_whole_log) | SY-28, SY-27 | a peer that withholds from its counterpart the events a type or tag filter matches, among those the rule's log carries |
//! | [`undecodable_bytes_survive_the_peer`](rules::undecodable_bytes_survive_the_peer) | SY-35 | a peer that keeps payloads as text, and so hands back changed any bytes that are not UTF-8 |
//! | [`resume_survives_a_dropped_peer_handle`](rules::resume_survives_a_dropped_peer_handle) | SY-16 | a peer that keeps a reader's place in the handle, so a token honoured on the handle that issued it is ignored by a new one, which starts again from the beginning |
//! | [`retention_gap_is_reported_not_silent`](rules::retention_gap_is_reported_not_silent) | SY-32 | a peer that compacts and answers a token below its floor, or the start, with a strict subset in silence, or refuses it as anything but `Reseed`; skipped unless the fixture declares [`COMPACTION`](SyncFixture::COMPACTION) |
//! | [`a_pull_never_stalls_behind_an_oversized_group`](rules::a_pull_never_stalls_behind_an_oversized_group) | SY-41 | a peer that answers every pull with nothing once a group over its declared limits heads the page; skipped unless the fixture declares [`OVERSIZED_GROUP`](SyncFixture::OVERSIZED_GROUP) |
//!
//! Each rule names a wrong implementation, and that implementation lives in
//! this crate's `tests/wrong_peers.rs` — SY-18's in `tests/wrong_limits.rs`,
//! over [`KvCappedFixture`], its batch rule's in `tests/wrong_peers.rs`,
//! SY-23's in `tests/wrong_orders.rs`, SY-28's in `tests/wrong_scopes.rs`,
//! SY-31's across a reopen in `tests/wrong_reopens.rs`, SY-32's in
//! `tests/wrong_retention.rs`, SY-41's in `tests/wrong_oversized.rs`, and
//! SY-33's in `tests/wrong_refusals.rs` —
//! where the rule is shown to fail it. A rule no
//! peer can fail is decorative. The mount also emits
//! `every_declined_capability_is_stated_by_this_fixture`, which fails a
//! fixture that leaves [`REOPEN`](SyncFixture::REOPEN) at this crate's default
//! declension ([`sync_declensions_are_stated`]).
//!
//! **No peer or ingest rule decodes a payload** (SY-35), and **no rule in
//! [`rules`] holds two peers** (SY-8). [`rules`] says how the rules keep both. The model family
//! below is the one exception to the second, and its module says why.
//!
//! # The model family
//!
//! Behind the off-by-default `proptest` feature, and absent on wasm32 because
//! `proptest` does not build there. `sync_model` generates peer topologies of
//! three to six peers — chains whose ends never meet included — and drives them
//! from one seed through writes, partitions, lost acks, duplicated pushes and
//! delayed pages, then checks every peer at quiescence against a model of its
//! own. It opens **one fixture per node**, so the fixture expression must build
//! a fresh, isolated peer each time it is evaluated.
//!
//! | Rule | Clause | What it rejects |
//! |---|---|---|
//! | `transitive_convergence_over_a_partial_mesh` | SY-24, SY-4 | a peer that quarantines what it accepted, or never forwards it |
//! | `redelivery_of_an_accepted_group_is_a_no_op` | SY-11 | a peer that dedupes per batch (SF-03), or miscounts its acknowledgement |
//! | `forwarding_order_is_arrival_order` | SY-25 | a peer that re-sorts what it forwards |
//!
//! The names are written out rather than linked, because the module they live
//! in does not exist without the feature. A failure names its seed in hex and
//! the smallest scenario it shrank to; `tests/wrong_topologies.rs` pins every
//! rule's verdict against four wrong peers.
//!
//! ```
//! # macro_rules! ignore { ($($t:tt)*) => {} }
//! # ignore! {
//! #[cfg(not(target_arch = "wasm32"))]
//! happenstance_sync_testkit::sync_model_conformance!(
//!     happenstance_sync_testkit::MemorySyncFixture::new()
//! );
//! # }
//! ```
//!
//! # The ingest family
//!
//! The other side of a peer: the store an
//! [`IngestStore`](happenstance_sync::IngestStore) writes into. A store adapter
//! that implements the port mounts it beside the event-store suite:
//!
//! ```
//! # macro_rules! ignore { ($($t:tt)*) => {} }
//! # ignore! {
//! happenstance_sync_testkit::ingest_store_conformance!(
//!     happenstance_sync_testkit::MemoryIngestFixture::new()
//! );
//! # }
//! ```
//!
//! The expression builds an [`IngestFixture`], whose store is both an
//! `EventStore` and an `IngestStore`. The reference is
//! [`MemoryIngestFixture`], over `happenstance-sync`'s `MemoryIngestStore`;
//! `happenstance-sqlite`'s spike and the Durable Object mount the family too.
//!
//! | Rule | Clause | What it rejects |
//! |---|---|---|
//! | [`ingest_preserves_origin_identity`](ingest_rules::ingest_preserves_origin_identity) | VT-5 | a store that re-mints an ingested event |
//! | [`ingest_preserves_the_recorded_time`](ingest_rules::ingest_preserves_the_recorded_time) | VT-9 | a store that restamps an ingested event with its arrival time, keeps whole seconds, holds a time before 1970 as the epoch, holds times non-decreasing with position, binds one time per group, or clamps a future time to its own clock |
//! | [`ingested_events_land_above_the_local_head`](ingest_rules::ingested_events_land_above_the_local_head) | SY-5 | an order-preserving merge, which hides an event below a checkpoint already read past |
//! | [`two_peers_disagree_on_total_order`](ingest_rules::two_peers_disagree_on_total_order) | SY-19 | a store that compares a condition's `after` with an ingested event's origin position, so a current decision is refused or a stale one accepted |
//! | [`dedupe_reaches_identity_without_decoding`](ingest_rules::dedupe_reaches_identity_without_decoding) | SY-12, SY-11, SY-3 | content-keyed dedupe, and a compensation written again on redelivery |
//! | [`an_unheld_own_identity_stops_the_ingest`](ingest_rules::an_unheld_own_identity_stops_the_ingest) | SY-38 | a dropped claim, a check of the batch's head only, a group-by-group commit, a claim hidden by the call's own compensation, and a refused held echo |
//! | [`ingest_group_is_atomic_under_a_mid_group_fault`](ingest_rules::ingest_group_is_atomic_under_a_mid_group_fault) | SY-30 | a group written in chunks without a transaction, a compensation committed apart, a fault answered `Ok`, and an armed fault that never fires |
//! | [`ingest_validates_every_event_not_the_head`](ingest_rules::ingest_validates_every_event_not_the_head) | SY-18 | per-event ceilings checked on each group's head only, a compensation never checked, and a ceiling off by one |
//! | [`ingest_holds_the_call_to_its_tags_per_batch_ceiling`](ingest_rules::ingest_holds_the_call_to_its_tags_per_batch_ceiling) | VT-36, SY-18 | a tags-per-batch ceiling held to each group apart, a compensation left out of the total, a ceiling off by one, and a total refused as per-event, `Park` rather than `Split` |
//! | [`ingest_holds_the_call_to_its_events_per_batch_ceiling`](ingest_rules::ingest_holds_the_call_to_its_events_per_batch_ceiling) | VT-24 | an events-per-call ceiling held to each group apart, a compensation left out of the length, a ceiling off by one, and a call refused after it was written |
//! | [`the_losing_event_is_never_read_unresolved`](ingest_rules::the_losing_event_is_never_read_unresolved) | SY-2 | a store that commits the losing event of an adjudicated conflict, awaits, and only then commits its compensation, so a reader inside the call reads the loser unresolved |
//! | [`only_the_adjudicator_compensates`](ingest_rules::only_the_adjudicator_compensates) | SY-7 | a compensation minted under an incarnation the store never read, so its log names an author nobody assigned |
//! | [`directional_merge_rules_compose`](ingest_rules::directional_merge_rules_compose) | SY-10 | a store with the merge rule built in, which answers a group whose travelling guard its log breaks with a reversal of its own, and so judges, as a spoke, what the hub sends; and one that re-mints its own claim when a peer's claim on the seat arrives |
//! | [`bulk_ingest_is_idempotent_in_bounded_round_trips`](ingest_rules::bulk_ingest_is_idempotent_in_bounded_round_trips) | SY-14, VT-24 | a store that consults what it holds for the first 64 events of a call only and writes a held event past them again, and one that refuses a call of VT-24's 128 events as over its batch limit |
//! | [`a_removed_event_is_not_readmitted`](ingest_rules::a_removed_event_is_not_readmitted) | SY-40, SY-38, SY-11, SY-42 | a store that dedupes only against what it holds and re-admits a removed foreign event, one that refuses a removed own event as an unheld claim, one that skips every unheld own claim once anything was removed, one that keeps its removal record per handle, one that compensates a group of removed and held events, and one that reports a removed identity as reused |
//! | [`a_reused_identity_is_skipped_and_reported`](ingest_rules::a_reused_identity_is_skipped_and_reported) | SY-42 | a store that skips an event under a held identity in silence whatever it says, one that refuses the call for it, one that reports only the first, one that compares only the payload or a rounded time, one that misses two events under one identity in a single call, and one that keeps the newcomer |
//! | [`a_guard_holds_against_a_concurrent_ingest`](ingest_rules::a_guard_holds_against_a_concurrent_ingest) | ES-25 | a store that decides a guard, awaits, and writes on that verdict although an ingest landed what the guard forbids in between |
//!
//! Each wrong store lives in `tests/wrong_ingest_stores.rs`, where a test runs
//! the whole family against it and asserts it fails exactly its rule.
//!
//! SY-7's rule opens **two** stores, so a fixture must give each store it
//! opens a fresh incarnation, and the rule fails one that does not. It plays
//! the runner above them and holds the adjudicator assignment itself,
//! mounting `happenstance-sync`'s shipped `runner::Adjudicate` hook: a seat
//! rule on the adjudicator and `runner::Accept` on the other (#450). What it
//! holds the store to is the identity a compensation is filed under; that the
//! shipped runner writes none under `Accept` is `happenstance-sync`'s own
//! tests'. Every peer adjudicating, the configuration SY-7 forbids, is run by
//! the clause's falsification test in this crate's own unit tests, which
//! records the two compensations it leaves for one conflict.
//!
//! SY-10's rule opens two stores for each of its two walks, hub and spoke and
//! peer to peer, under the same requirement. It plays a runner that mounts one
//! merge rule per direction of the edge through the same hook: the hub
//! adjudicates what the spoke pushes, and the spoke takes what the hub sends
//! unjudged. What it holds the store to is writing what each direction hands
//! it and nothing of its own. The hub's rule run on the spoke as well is the
//! clause's falsification test, in this crate's unit tests, and the shipped
//! `runner::Edge` is held to its half in `happenstance-sync`'s own tests,
//! against wrong runners that each mount a rule where they should not. SY-33's
//! rule, which must exempt SY-38's refusal (ADR-0098), is not written yet; the
//! exemption is carried forward to it.
//!
//! ## Capabilities
//!
//! Four rules need the fixture's co-operation, and say so rather than pass
//! when they do not get it. SY-30's needs
//! [`MID_GROUP_FAULT`](IngestFixture::MID_GROUP_FAULT) and
//! [`arm_mid_group_fault`](IngestFixture::arm_mid_group_fault), because only
//! the adapter can fail its own write between two rows. SY-18's reads
//! [`MAX_EVENT_DATA_LEN`](IngestFixture::MAX_EVENT_DATA_LEN),
//! [`MAX_TAGS_PER_EVENT`](IngestFixture::MAX_TAGS_PER_EVENT) and
//! [`MAX_METADATA_LEN`](IngestFixture::MAX_METADATA_LEN), each mirrored from
//! the adapter's own constant. VT-36's reads
//! [`MAX_TAGS_PER_BATCH`](IngestFixture::MAX_TAGS_PER_BATCH), mirrored the
//! same way; only a store whose call has a tags wall of its own states one,
//! today `happenstance-cloudflare`'s. VT-24's reads
//! [`MAX_EVENTS_PER_BATCH`](IngestFixture::MAX_EVENTS_PER_BATCH), which each
//! shipped adapter's fixture states, and VT-36's checks its own ceiling is
//! reachable under it.
//! [`MemoryIngestFixture`] declines the fault in its own words and declares
//! no ceiling, so it reports all four rules skipped; the faithful store in
//! `tests/wrong_ingest_stores.rs` runs them, and `happenstance-sqlite`'s
//! ingest spike runs all but VT-36's. The mount also emits
//! `every_declined_capability_is_stated_by_this_fixture`, which fails a
//! fixture whose declension is this crate's default
//! ([`ingest_declensions_are_stated`]).
//!
//! # The write-group family
//!
//! A store that a runner or a [`StoreSyncPeer`](happenstance_sync::StoreSyncPeer)
//! reads from must hand its log back in the writes that made it (SY-39), so a
//! relay forwards each write as one group with its guard (SY-30). The family
//! mounts on the same [`IngestFixture`], whose store must also implement
//! [`WriteGroupStore`](happenstance_sync::WriteGroupStore):
//!
//! ```
//! # macro_rules! ignore { ($($t:tt)*) => {} }
//! # ignore! {
//! happenstance_sync_testkit::write_group_store_conformance!(
//!     happenstance_sync_testkit::MemoryIngestFixture::new()
//! );
//! # }
//! ```
//!
//! | Rule | Clause | What it rejects |
//! |---|---|---|
//! | [`an_append_reads_back_as_one_group`](write_group_rules::an_append_reads_back_as_one_group) | SY-39 | a store that records no groups, and one that merges adjacent appends |
//! | [`an_ingested_group_keeps_its_boundary_and_guard`](write_group_rules::an_ingested_group_keeps_its_boundary_and_guard) | SY-39, SY-30 | a store that drops an ingested group's guard, or merges what one call ingested |
//! | [`compensation_joins_its_group`](write_group_rules::compensation_joins_its_group) | SY-39, SY-2 | a store that records a compensation as a group of its own |
//! | [`a_group_after_a_redelivery_is_named_by_its_first_landed_row`](write_group_rules::a_group_after_a_redelivery_is_named_by_its_first_landed_row) | SY-39, SY-11 | a store that names a group by the first position it allocated, not the first row it wrote |
//! | [`a_read_never_cuts_a_group`](write_group_rules::a_read_never_cuts_a_group) | SY-39 | a page filled by event, a first group skipped for being too large, and a resume above a row position |
//! | [`pages_chain_on_first_and_end_with_nothing`](write_group_rules::pages_chain_on_first_and_end_with_nothing) | SY-39, SY-37 | a page its budget cut that says nothing is waiting |
//! | [`interleaved_appends_read_back_whole_in_first_order`](write_group_rules::interleaved_appends_read_back_whole_in_first_order) | SY-39 | a read in position order that closes a group at another's row. Skipped unless the fixture declares `INTERLEAVED_APPENDS` |
//! | [`wire_condition_with_after_is_refused`](write_group_rules::wire_condition_with_after_is_refused) | SY-6, ES-29 | a store that evaluates a foreign guard's `after` and drops the fact, and one that keeps a position-relative guard as evidence |
//!
//! Each wrong store lives in `tests/wrong_write_group_stores.rs`, where a test
//! runs the whole family against it and asserts the exact set it fails.
//!
//! # The convergence family
//!
//! Not an adapter's bar but a projection's: a fold that declares itself
//! convergent, by implementing
//! [`ConvergentProjection`](happenstance::ConvergentProjection), is run under
//! two interleavings of one set of events from two origins, and its read
//! models must be byte-identical; and run over one arrival order numbered
//! twice, densely and offset with gaps, and its read models must again be
//! byte-identical. The rules are called directly over a
//! [`ConvergenceFixture`]; there is no mounting macro, because there is no
//! adapter to mount them beside and no capability to decline.
//!
//! | Rule | Clause | What it rejects |
//! |---|---|---|
//! | [`convergent_projection_is_interleaving_independent`](convergence_rules::convergent_projection_is_interleaving_independent) | SY-20 | `unit-ledger`, and any declared fold whose answer depends on arrival order |
//! | [`convergent_projection_cannot_observe_local_position`](convergence_rules::convergent_projection_cannot_observe_local_position) | SY-21 | a declared fold that writes its checkpoint, a local position, into its read model |
//! | [`non_convergent_projections_are_excluded_not_failed`](convergence_rules::non_convergent_projections_are_excluded_not_failed) | SY-22 | a check with no exclusion, which fails FIFO cost layers, and a check that does not really reorder |
//!
//! A payload is decoded here, and only by the projection under test: a fold
//! reads its events, which is what makes it a fold. The check itself reads no
//! event at all: it compares the bytes of two read models. What the runner
//! reads to select and route events is their type and the projection's scope
//! tags, which is what SY-35 requires. The wrong projections live in
//! `tests/wrong_projections.rs`.
//! [`StockOnHandFixture`] and [`CostLayersFixture`] are the reference cases:
//! one domain, a sum that converges and a FIFO queue that cannot.
//!
//! # The restore family
//!
//! VT-6's restore half: a peer whose store is restored from a backup must not
//! hand back an identity it already issued to a different event. Mounted on a
//! [`RestoreFixture`], which supplies what no peer port has, a writer of the
//! store's own events, a backup and a restore, and runs the adapter's
//! documented post-restore procedure (VT-6's re-mint) as part of the restore:
//!
//! ```
//! # macro_rules! ignore { ($($t:tt)*) => {} }
//! # ignore! {
//! happenstance_sync_testkit::restore_conformance!(
//!     happenstance_sync_testkit::MemoryRestoreFixture::new()
//! );
//! # }
//! ```
//!
//! | Rule | Clause | What it rejects |
//! |---|---|---|
//! | [`restored_peer_does_not_reissue_identities`](restore_rules::restored_peer_does_not_reissue_identities) | VT-6 | a store whose identity survives a restore, so a new event takes an identity a lost one was issued; a restore that restores nothing; and a store that stamps its current incarnation on what it reads back, so a re-mint rewrites restored history |
//!
//! A family of its own rather than a capability on [`SyncFixture`]: a peer
//! that issues no identity of its own, as `MemorySyncPeer` does not, has
//! nothing a restore could reissue, and every rule of the peer family is held
//! against peers built on it. [`MemoryRestoreFixture`], a store peer over the
//! in-memory oracle that restores into a fresh incarnation, is the reference;
//! the wrong peers live in `tests/wrong_restores.rs`, and
//! `happenstance-postgres`, `-neon` and `-cloudflare` mount the family with their
//! re-mint and run the same sequence without it as a negative control.
//!
//! # The watermark family
//!
//! A projection store's bar, not a peer's: the store a runner keeps its
//! per-peer confirmation watermark in, beside the read model whose rows
//! depend on it (SY-31). The rule takes the
//! [`ProjectionFixture`](happenstance_testkit::ProjectionFixture) a projection
//! adapter already mounts the projection suite with, and is called directly,
//! as the convergence family's are:
//!
//! ```
//! # macro_rules! ignore { ($($t:tt)*) => {} }
//! # ignore! {
//! #[tokio::test]
//! async fn watermark_advances_transactionally_with_a_read_model()
//! -> Result<(), happenstance_sync_testkit::Violation> {
//!     happenstance_sync_testkit::watermark_rules::watermark_advances_transactionally_with_a_read_model(
//!         async || happenstance_testkit::fixtures::MemoryProjectionFixture::new(),
//!     )
//!     .await?
//!     .report("watermark_advances_transactionally_with_a_read_model");
//!     Ok(())
//! }
//! # }
//! ```
//!
//! | Rule | Clause | What it rejects |
//! |---|---|---|
//! | [`watermark_advances_transactionally_with_a_read_model`](watermark_rules::watermark_advances_transactionally_with_a_read_model) | SY-31 | a store that refuses the reserved `sync/` prefix, keeps a watermark in its handle, keys every peer's watermark alike, or upserts one around the port's regression check |
//!
//! The rule plays the runner, with the shipped
//! [`Edge`](happenstance_sync::runner::Edge) and its
//! [`Watermark`](happenstance_sync::runner::Watermark), so what it holds the
//! store to is what that runner asks of it. The wrong stores live in
//! `tests/wrong_watermark_stores.rs`.
//!
//! # Harnesses
//!
//! To add an attribute to every test, such as `#[ignore = "needs a server"]`,
//! pass `attributes = [#[tokio::test] #[ignore = "..."]]` where you would pass
//! `emit`. Each suite macro here takes it, and `happenstance-testkit`'s front
//! page shows the whole form.
//!
//! The emitter is a parameter, as in the event-store family, so the suite never
//! decides which runtime a peer is tested on:
//! [`emit_sync_tokio!`](crate::emit_sync_tokio) (the default),
//! [`emit_sync_blocking!`](crate::emit_sync_blocking) — no runtime and no
//! `Send` bound, which is what a `!Send` peer runs under — and
//! [`emit_sync_wasm!`](crate::emit_sync_wasm). The ingest family has
//! [`emit_ingest_tokio!`](crate::emit_ingest_tokio) (the default),
//! [`emit_ingest_blocking!`](crate::emit_ingest_blocking) and
//! [`emit_ingest_wasm!`](crate::emit_ingest_wasm), the Durable Object's. The
//! write-group family has
//! [`emit_write_group_tokio!`](crate::emit_write_group_tokio) (the default),
//! [`emit_write_group_blocking!`](crate::emit_write_group_blocking) and
//! [`emit_write_group_wasm!`](crate::emit_write_group_wasm). The restore
//! family has [`emit_restore_tokio!`](crate::emit_restore_tokio) (the default)
//! and [`emit_restore_blocking!`](crate::emit_restore_blocking).
//!
//! # Failure is a value
//!
//! A rule returns `Result<RuleOutcome, Violation>` and an emitted test returns
//! `Result<(), Violation>`, so a breach reaches the test runner as an error
//! naming its clause. [`Violation`] says why this family does not panic as the
//! other two do.
//!
//! # Features
//!
//! * **`proptest`**, off by default: the model family above. Absent on wasm32
//!   whatever the feature says, because `proptest` does not build there.

#![cfg_attr(docsrs, feature(doc_cfg))]
#![cfg_attr(doctest, doc = include_str!("../README.md"))]

extern crate alloc;

mod fixture;
mod kv_capped;
// `sync_suite.rs` and not `suite.rs`: the specification cites the event-store
// family's file by bare name, and `cargo xtask spec-trace` refuses a bare name
// two files answer to.
mod sync_suite;
mod violation;
// Declared after the existing modules so their line numbers do not move. The
// gate is `happenstance-testkit`'s `model`'s: `proptest` does not build for
// wasm32, and a Cargo feature is not target-scoped.
#[cfg(all(feature = "proptest", not(target_arch = "wasm32")))]
#[cfg_attr(docsrs, doc(cfg(feature = "proptest")))]
pub mod sync_model;

pub use fixture::{
    Landed, MAX_PROVOKED_BATCH_BYTES, MAX_PROVOKED_BATCH_EVENTS, MemorySyncFixture,
    MemorySyncHandle, Refusal, RefusalsOf, SyncFixture, UNSTATED_COMPACTION,
    UNSTATED_OVERSIZED_GROUP, UNSTATED_SYNC_REOPEN, batch_over_the_limit, land_in_store,
    oversized_push_refusal, sync_declensions_are_stated,
};
pub use kv_capped::{KV_VALUE_CAP, KvCappedFixture, KvCappedPeer, KvPeerError};
pub use sync_suite::{
    BYTE_LOG_REFUSED_REASON, COUNT_LOG_REFUSED_REASON, LOG_REFUSED, NO_CONFIRMATION,
    NO_CONFIRMATION_REASON, NO_OVERSIZED_GROUP_REASON, NO_SECOND_PAGE, NO_SECOND_PAGE_REASON,
    rules,
};
pub use violation::Violation;

// The ingest family (#108), declared after the peer families so their lines
// do not move.
mod ingest_fixture;
// `ingest_suite.rs` for `sync_suite.rs`'s reason: a bare name two files answer
// to is one `cargo xtask spec-trace` refuses.
mod ingest_suite;
pub use ingest_fixture::{
    IngestFixture, MemoryIngestFixture, MemoryIngestHandle, UNSTATED_INGEST_REMOVAL,
    UNSTATED_INTERLEAVED_APPENDS, UNSTATED_MID_GROUP_FAULT, ingest_declensions_are_stated,
};
pub use ingest_suite::{
    MAX_PROVOKED_TAGS, MAX_PROVOKED_TAGS_PER_BATCH, NO_EVENTS_PER_BATCH_LIMIT,
    NO_EVENTS_PER_BATCH_LIMIT_REASON, NO_HIDDEN_CLAIM, NO_HIDDEN_CLAIM_REASON, NO_PER_EVENT_LIMITS,
    NO_PER_EVENT_LIMITS_REASON, NO_TAGS_PER_BATCH_LIMIT, NO_TAGS_PER_BATCH_LIMIT_REASON,
    TAGS_PER_BATCH_PAST_THE_CALL_LENGTH_REASON, ingest_rules,
};

// The write-group family (#420), declared after the ingest family for the
// same reason, and mounted on its fixture.
mod write_group_suite;
pub use write_group_suite::write_group_rules;

// The convergence family (#141), declared after the others so their lines do
// not move. `convergence_suite.rs` and not `convergence.rs`: `happenstance`
// has a `src/convergence.rs` and a `tests/convergence.rs`, and
// `cargo xtask spec-trace` refuses a bare name two files answer to.
mod convergence_fixture;
mod convergence_suite;
pub use convergence_fixture::{
    ConvergenceFixture, CostLayers, CostLayersFixture, EventOf, Stock, StockOnHand,
    StockOnHandFixture, StoreOf,
};
pub use convergence_suite::convergence_rules;

// The restore family (#133), declared after the others so their lines do not
// move. `restore_suite.rs` for `sync_suite.rs`'s reason.
mod restore_fixture;
mod restore_suite;
pub use restore_fixture::{MemoryRestoreFixture, RestoreFixture};
pub use restore_suite::restore_rules;

// The watermark family (#143), declared after the others so their lines do
// not move. `watermark_suite.rs` for `sync_suite.rs`'s reason.
mod watermark_suite;
pub use watermark_suite::watermark_rules;

/// Generates the ingest conformance suite for a store adapter.
///
/// Takes an expression that produces an [`IngestFixture`]. The rule list is
/// not written here; it comes from
/// [`for_each_ingest_store_rule!`](crate::for_each_ingest_store_rule), which
/// is the only place it is written at all.
///
/// # Examples
///
/// The default harness, `#[tokio::test]`:
///
/// ```
/// # macro_rules! ignore { ($($t:tt)*) => {} }
/// # ignore! {
/// happenstance_sync_testkit::ingest_store_conformance!(
///     happenstance_sync_testkit::MemoryIngestFixture::new()
/// );
/// # }
/// ```
///
/// A different harness, and a module name of your own:
///
/// ```
/// # macro_rules! ignore { ($($t:tt)*) => {} }
/// # ignore! {
/// happenstance_sync_testkit::ingest_store_conformance!(
///     mod_name = blocking_ingest_conformance,
///     emit = happenstance_sync_testkit::emit_ingest_blocking,
///     fixture = super::MyFixture::new()
/// );
/// # }
/// ```
#[macro_export]
macro_rules! ingest_store_conformance {
    (mod_name = $mod_name:ident, emit = $emit:path, fixture = $fixture:expr) => {
        mod $mod_name {
            // Hoisted behind a function, as in the other families, so an
            // emitter needs to know nothing about the fixture's type.
            // Re-evaluated per call, so every arrangement gets its own fixture.
            async fn __ingest_fixture() -> impl $crate::__private::IngestFixture {
                $fixture
            }

            // CF-18's machine-checked half, emitted here rather than through
            // `$emit` so a caller's emitter cannot drop it:
            // `happenstance_testkit::event_store_conformance!`'s copy carries
            // the argument, and the reason the `cfg_attr` pair stays inert on
            // a native build.
            #[cfg_attr(not(target_arch = "wasm32"), test)]
            #[cfg_attr(target_arch = "wasm32", ::wasm_bindgen_test::wasm_bindgen_test)]
            fn every_declined_capability_is_stated_by_this_fixture()
            -> ::core::result::Result<(), $crate::Violation> {
                $crate::ingest_declensions_are_stated(__ingest_fixture)
            }

            $crate::for_each_ingest_store_rule!($emit);
        }
    };
    (mod_name = $mod_name:ident, attributes = $attributes:tt, fixture = $fixture:expr) => {
        $crate::__emitter_with_attributes!(
            $mod_name $ ingest_rules __ingest_fixture $attributes
        );
        $crate::ingest_store_conformance!(
            mod_name = $mod_name,
            emit = $mod_name,
            fixture = $fixture
        );
    };
    (mod_name = $mod_name:ident, fixture = $fixture:expr) => {
        $crate::ingest_store_conformance!(
            mod_name = $mod_name,
            emit = $crate::emit_ingest_tokio,
            fixture = $fixture
        );
    };
    ($fixture:expr) => {
        $crate::ingest_store_conformance!(
            mod_name = ingest_conformance,
            emit = $crate::emit_ingest_tokio,
            fixture = $fixture
        );
    };
}

/// Generates the write-group conformance suite for a store adapter.
///
/// Takes an expression that produces an [`IngestFixture`] whose store also
/// implements [`WriteGroupStore`](happenstance_sync::WriteGroupStore). The
/// rule list comes from
/// [`for_each_write_group_rule!`](crate::for_each_write_group_rule).
///
/// # Examples
///
/// ```
/// # macro_rules! ignore { ($($t:tt)*) => {} }
/// # ignore! {
/// happenstance_sync_testkit::write_group_store_conformance!(
///     happenstance_sync_testkit::MemoryIngestFixture::new()
/// );
/// # }
/// ```
///
/// A different harness, and a module name of your own:
///
/// ```
/// # macro_rules! ignore { ($($t:tt)*) => {} }
/// # ignore! {
/// happenstance_sync_testkit::write_group_store_conformance!(
///     mod_name = blocking_write_group_conformance,
///     emit = happenstance_sync_testkit::emit_write_group_blocking,
///     fixture = super::MyFixture::new()
/// );
/// # }
/// ```
#[macro_export]
macro_rules! write_group_store_conformance {
    (mod_name = $mod_name:ident, emit = $emit:path, fixture = $fixture:expr) => {
        mod $mod_name {
            // Hoisted as in the ingest family; the opaque type names the one
            // extra bound every rule here needs.
            async fn __write_group_fixture()
            -> impl $crate::__private::IngestFixture<Store: $crate::__private::WriteGroupStore>
            {
                $fixture
            }

            $crate::for_each_write_group_rule!($emit);
        }
    };
    (mod_name = $mod_name:ident, attributes = $attributes:tt, fixture = $fixture:expr) => {
        $crate::__emitter_with_attributes!(
            $mod_name $ write_group_rules __write_group_fixture $attributes
        );
        $crate::write_group_store_conformance!(
            mod_name = $mod_name,
            emit = $mod_name,
            fixture = $fixture
        );
    };
    (mod_name = $mod_name:ident, fixture = $fixture:expr) => {
        $crate::write_group_store_conformance!(
            mod_name = $mod_name,
            emit = $crate::emit_write_group_tokio,
            fixture = $fixture
        );
    };
    ($fixture:expr) => {
        $crate::write_group_store_conformance!(
            mod_name = write_group_conformance,
            emit = $crate::emit_write_group_tokio,
            fixture = $fixture
        );
    };
}

/// Generates the sync conformance suite for a peer adapter.
///
/// Takes an expression that produces a [`SyncFixture`]. The rule list is not
/// written here; it comes from
/// [`for_each_sync_peer_rule!`](crate::for_each_sync_peer_rule), which is the
/// only place it is written at all.
///
/// # Examples
///
/// The default harness, `#[tokio::test]`:
///
/// ```
/// # macro_rules! ignore { ($($t:tt)*) => {} }
/// # ignore! {
/// happenstance_sync_testkit::sync_peer_conformance!(
///     happenstance_sync_testkit::MemorySyncFixture::new()
/// );
/// # }
/// ```
///
/// A different harness, and a module name of your own so two mounts can share
/// a file:
///
/// ```
/// # macro_rules! ignore { ($($t:tt)*) => {} }
/// # ignore! {
/// happenstance_sync_testkit::sync_peer_conformance!(
///     mod_name = blocking_sync_conformance,
///     emit = happenstance_sync_testkit::emit_sync_blocking,
///     fixture = super::MyFixture::new()
/// );
/// # }
/// ```
#[macro_export]
macro_rules! sync_peer_conformance {
    (mod_name = $mod_name:ident, emit = $emit:path, fixture = $fixture:expr) => {
        mod $mod_name {
            // Hoisted behind a function, as in the event-store family, so an
            // emitter needs to know nothing about the fixture's type; `async`
            // because a real fixture's construction is I/O. Re-evaluated per
            // test, so every rule gets its own fixture.
            async fn __conformance_fixture() -> impl $crate::__private::SyncFixture {
                $fixture
            }

            // CF-18's machine-checked half, emitted here rather than through
            // `$emit` so a caller's emitter cannot drop it, as the ingest
            // family's is.
            #[cfg_attr(not(target_arch = "wasm32"), test)]
            #[cfg_attr(target_arch = "wasm32", ::wasm_bindgen_test::wasm_bindgen_test)]
            fn every_declined_capability_is_stated_by_this_fixture()
            -> ::core::result::Result<(), $crate::Violation> {
                $crate::sync_declensions_are_stated(__conformance_fixture)
            }

            $crate::for_each_sync_peer_rule!($emit);
        }
    };
    (mod_name = $mod_name:ident, attributes = $attributes:tt, fixture = $fixture:expr) => {
        $crate::__emitter_with_attributes!(
            $mod_name $ rules __conformance_fixture $attributes
        );
        $crate::sync_peer_conformance!(
            mod_name = $mod_name,
            emit = $mod_name,
            fixture = $fixture
        );
    };
    (mod_name = $mod_name:ident, fixture = $fixture:expr) => {
        $crate::sync_peer_conformance!(
            mod_name = $mod_name,
            emit = $crate::emit_sync_tokio,
            fixture = $fixture
        );
    };
    ($fixture:expr) => {
        $crate::sync_peer_conformance!(
            mod_name = sync_conformance,
            emit = $crate::emit_sync_tokio,
            fixture = $fixture
        );
    };
}

/// Generates the restore conformance suite for a peer adapter.
///
/// Takes an expression that produces a [`RestoreFixture`]. The rule list comes
/// from [`for_each_restore_rule!`](crate::for_each_restore_rule).
///
/// # Examples
///
/// The default harness, `#[tokio::test]`:
///
/// ```
/// # macro_rules! ignore { ($($t:tt)*) => {} }
/// # ignore! {
/// happenstance_sync_testkit::restore_conformance!(
///     happenstance_sync_testkit::MemoryRestoreFixture::new()
/// );
/// # }
/// ```
///
/// A different harness, and a module name of your own:
///
/// ```
/// # macro_rules! ignore { ($($t:tt)*) => {} }
/// # ignore! {
/// happenstance_sync_testkit::restore_conformance!(
///     mod_name = blocking_restore_conformance,
///     emit = happenstance_sync_testkit::emit_restore_blocking,
///     fixture = super::MyFixture::new()
/// );
/// # }
/// ```
#[macro_export]
macro_rules! restore_conformance {
    (mod_name = $mod_name:ident, emit = $emit:path, fixture = $fixture:expr) => {
        mod $mod_name {
            // Hoisted as in the other families. Re-evaluated per rule, so
            // every rule gets its own fixture.
            async fn __restore_fixture() -> impl $crate::__private::RestoreFixture {
                $fixture
            }

            $crate::for_each_restore_rule!($emit);
        }
    };
    (mod_name = $mod_name:ident, attributes = $attributes:tt, fixture = $fixture:expr) => {
        $crate::__emitter_with_attributes!(
            $mod_name $ restore_rules __restore_fixture $attributes
        );
        $crate::restore_conformance!(
            mod_name = $mod_name,
            emit = $mod_name,
            fixture = $fixture
        );
    };
    (mod_name = $mod_name:ident, fixture = $fixture:expr) => {
        $crate::restore_conformance!(
            mod_name = $mod_name,
            emit = $crate::emit_restore_tokio,
            fixture = $fixture
        );
    };
    ($fixture:expr) => {
        $crate::restore_conformance!(
            mod_name = restore_conformance,
            emit = $crate::emit_restore_tokio,
            fixture = $fixture
        );
    };
}

/// What the macro expansions name, so a caller need not have this crate's
/// dependencies in scope under any particular name. Not promised.
#[doc(hidden)]
pub mod __private {
    pub use crate::fixture::SyncFixture;
    pub use crate::ingest_fixture::IngestFixture;
    pub use crate::ingest_suite::ingest_rules;
    pub use crate::restore_fixture::RestoreFixture;
    pub use crate::restore_suite::restore_rules;
    #[cfg(all(feature = "proptest", not(target_arch = "wasm32")))]
    pub use crate::sync_model::rules as model_rules;
    pub use crate::sync_suite::rules;
    pub use crate::write_group_suite::write_group_rules;
    pub use happenstance_sync::WriteGroupStore;
    pub use happenstance_testkit::block_on;
}
