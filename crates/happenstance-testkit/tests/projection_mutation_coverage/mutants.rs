//! The wrong projection stores.
//!
//! Every store here is a defect somebody would ship. That is CF-4's bar and it is
//! the whole difference between a mutant and a saboteur: `struct AlwaysWrong`
//! satisfies `every_projection_rule_has_a_mutant` mechanically and proves
//! nothing, because no author would have written it. Each entry names the adapter
//! shape it comes from in its `REGISTRY` row.
//!
//! Two entries, at the end, are wrong **fixtures** rather than wrong stores:
//! `NoopProtectFixture` wraps the correct core and declares a capability its
//! hook does not supply (CF-43), and `UnreopenedProjectionFixture` declares
//! `REOPEN` and forgets the `reopen` override. They are subjects like the
//! others, so they are registered like them, but they are written as
//! `ProjectionFixture` impls rather than as `impl Defect`.
//!
//! # How to add one
//!
//! 1. Write the defect here as an `impl Defect` overriding **one** step.
//! 2. Add its fixture type to `for_each_projection_mutant!` in
//!    `tests/projection_mutation_coverage.rs`.
//! 3. Add its `Declared` row to `REGISTRY` in the same file: the exact set of
//!    rules it fails, its provenance, its `FailureMode`, and — wherever the rule
//!    carries more than one assertion — an `expect` pin per rule naming the one
//!    this defect is supposed to trip.
//!
//! Steps 2 and 3 are separate on purpose. The type enumeration and the claim
//! about it are the two lists that can drift, and
//! `projection_mutant_registry_is_exhaustive` exists to hold them together.

use core::cell::Cell;
use core::future::Future;

use happenstance_core::{
    Authority, Checkpoint, CommitError, ProjectionId, ResetError, SequencePosition,
};
use happenstance_testkit::{Capability, ProjectionFixture, Reopened};

use crate::correct::{Defect, MutantBatch, MutantError, MutantFixture, MutantStore, State, apply};
use crate::harness::ProjectionSubject;

/// Commits the checkpoint and discards the write set.
///
/// The store `spec/SPECIFICATION.md:6172-6179` names, and the natural shape for
/// any adapter whose read model lives somewhere other than its checkpoint table:
/// the checkpoint write goes through the adapter's own connection and the read
/// model's writes were handed to something else — a second pool, a queue, a
/// client the adapter forgot to flush. `commit` returns `Ok` because the half it
/// can see succeeded.
///
/// It fails `commit_is_atomic_with_the_read_model` at that rule's
/// both-present-or-both-absent assertion, and it passes
/// `commit_advances_the_checkpoint`, because the checkpoint really did advance.
/// The pair is what makes those two rules differential rather than duplicates.
pub(crate) struct CheckpointOnlyStore;

impl Defect for CheckpointOnlyStore {
    const NAME: &'static str = "CheckpointOnlyStore";

    fn commit_writes(
        state: &mut State,
        batch: &mut MutantBatch<Self>,
        key: &str,
        checkpoint: Checkpoint,
    ) {
        // The whole defect, and it is one line short of the correct step: the
        // checkpoint is recorded and `apply(state, batch)` is not called.
        //
        // **Delete this method and the rule goes green.** That reversal is the
        // demonstration — the difference between "the suite asserts PS-1" and
        // "the suite rejects a store that breaks PS-1" is exactly this body.
        let _ = batch;
        state.checkpoints.insert(key.to_owned(), checkpoint);
    }
}

/// A `commit` that returns `Ok` and makes **neither** write durable.
///
/// The adapter that executes the batch inside a transaction it never commits: the
/// statements go out, the connection is returned to the pool, the driver's
/// implicit rollback discards both halves, and the caller was told `Ok`. Every
/// driver that opens a transaction implicitly has produced this, and it is
/// invisible to any test that reads back through the connection that made the
/// write — which is why every rule in this family reads back through a fresh
/// handle.
///
/// It is the store `spec/SPECIFICATION.md:6153` leaves an em-dash for.
/// `commit_advances_the_checkpoint` is the only rule that rejects it, and that is
/// the interesting part: PS-1's MUST is a **coupling** rather than a progress
/// obligation, so "neither" satisfies the clause through its "or not at all" arm
/// and therefore *passes* `commit_is_atomic_with_the_read_model`. It is the one
/// store that separates the two baseline rules.
///
/// That observation is also the evidence
/// `.kb/open-questions/ps-1-states-no-progress-obligation.md` describes. It is
/// recorded here and in this store's provenance and **nowhere else**: PS-1 is
/// `[FROZEN]`, and whether the progress obligation joins it or earns a clause of
/// its own is `ps-clause-pairing-sweep`'s. Registering the mutant is this binary's
/// job; amending the clause is not.
pub(crate) struct UncommittedTransactionStore;

impl Defect for UncommittedTransactionStore {
    const NAME: &'static str = "UncommittedTransactionStore";

    fn commit_writes(
        state: &mut State,
        batch: &mut MutantBatch<Self>,
        key: &str,
        checkpoint: Checkpoint,
    ) {
        // The work is prepared and then never committed. Spelled as one `let _`
        // over all four arguments rather than an empty body, so that what the
        // correct step consumes is visibly *not* consumed here.
        let _ = (state, batch, key, checkpoint);
    }
}

/// A commit that applies the rows, fails on the checkpoint, and says so.
///
/// The partial apply §4.11 names for `failed_commit_leaves_both_unchanged`, and
/// the same adapter family `CheckpointOnlyStore` comes from with the failure
/// arriving one statement later: the read model is written row by row on one
/// connection, the checkpoint goes last, and when *that* write raises the adapter
/// reports the error honestly. Nothing is dishonest about the `Err` — the caller
/// is told the commit failed, and believes the batch was refused — but the rows
/// are already durable, so the projection has silently applied part of a batch
/// nobody will ever re-apply, and the checkpoint that would have recorded them is
/// not there.
///
/// It is what any adapter that forgot the transaction does the first time a write
/// fails, and it is invisible to every rule that only ever sees a commit succeed:
/// this store passes all seven of those, because its defect is reachable only
/// once a fault has been armed.
///
/// Modelled as the *rows* surviving rather than the checkpoint, because that is
/// the order a real adapter writes in — the read model is the bulk of the work
/// and the checkpoint is the last statement — and because the rule reads the row
/// back first, so the assertion that fires names the half that actually leaked.
pub(crate) struct PartialCommitStore;

impl Defect for PartialCommitStore {
    const NAME: &'static str = "PartialCommitStore";

    fn commit_under_fault(
        state: &mut State,
        batch: &mut MutantBatch<Self>,
        key: &str,
        checkpoint: Checkpoint,
    ) -> CommitError<MutantError> {
        // The whole defect: the rows go down and the checkpoint does not, and
        // the error is returned anyway. **Delete this method and the rule goes
        // green** — the correct step writes neither half.
        let _ = (key, checkpoint);
        apply(state, batch);
        CommitError::Store(MutantError::CommitFault)
    }
}

/// A `rollback` that releases its connection without issuing `ROLLBACK`.
///
/// The adapter whose batch is a live transaction and whose `rollback` clears the
/// Rust-side buffer, drops the guard and hands the connection back — never
/// sending the one statement that matters. `Ok` comes back, the caller believes
/// the work is undone, and the rows are still there. Every driver with implicit
/// transaction handling makes this available, and a test asserting only that
/// `rollback` returned `Ok` certifies it.
///
/// Modelled here as a `rollback` that **applies** the batch, because the correct
/// core buffers and therefore has no earlier moment at which the statements could
/// have gone out. The observable consequence is identical — rows durable after a
/// rollback that reported success — which is the only thing a conformance rule
/// can see.
pub(crate) struct UnrolledBackStore;

impl Defect for UnrolledBackStore {
    const NAME: &'static str = "UnrolledBackStore";

    fn rollback(state: &mut State, batch: &mut MutantBatch<Self>) {
        apply(state, batch);
    }
}

/// A batch whose `Drop` returns its pooled connection to nothing.
///
/// The defect a reviewer's probe actually found
/// (`spec/SPECIFICATION.md:5356-5368`): `begin` checks a connection out of the
/// pool, `commit` and `rollback` both return it, and the path nobody wrote a test
/// for — dropping the batch bare — leaks it. The store answers `Busy` from then
/// on. It is the store that makes PS-7's *second* half enforceable, because it
/// rolls the abandoned write back perfectly well and is still ruined.
pub(crate) struct PooledConnectionStore;

impl Defect for PooledConnectionStore {
    const NAME: &'static str = "PooledConnectionStore";

    fn release_the_connection(connection: &Cell<bool>) {
        // Returned to nothing.
        let _ = connection;
    }
}

/// A batch stamped per *type* rather than per instance.
///
/// The identity is a constant, so every store of this type accepts every other
/// one's batch. It is what an adapter author writes when they read "stamp the
/// batch" as "tag it with which store *kind* made it" — a `const`, a `Default`, a
/// hash of the connection string — and it is indistinguishable from correct in
/// any test that holds one store.
///
/// The corruption it permits is silent and cross-instance: a runner holding two
/// stores commits a batch of one projection's rows into the other's database.
pub(crate) struct TypeStampedBatchStore;

impl Defect for TypeStampedBatchStore {
    const NAME: &'static str = "TypeStampedBatchStore";

    fn mint_stamp() -> u64 {
        // A per-type identity. Note that it compares *equal* across instances,
        // which is the whole defect; the value itself is arbitrary.
        0
    }
}

/// A `commit` that validates `position` against what the batch wrote.
///
/// Named by the specification for this rule
/// (`spec/SPECIFICATION.md:6174-6179`), and the reason it is worth registering is
/// that it is **reasonable**: "advances `id`'s checkpoint to `position`" reads
/// like a claim about applied work, and without PS-21's rule an adapter that
/// enforced it would be exactly as conformant as one that did not. Two stores
/// could disagree and both pass, which is a silent interoperability difference
/// between two backends an application might swap.
///
/// What it costs in the field: a narrow projection — forty matches in
/// thirty-seven thousand events a day — can never move its checkpoint past a
/// range it applied nothing from, so it re-scans that range forever on every
/// restart.
pub(crate) struct ValidatingCommitStore;

impl Defect for ValidatingCommitStore {
    const NAME: &'static str = "ValidatingCommitStore";

    fn validate_position(batch: &MutantBatch<Self>) -> Option<CommitError<MutantError>> {
        if batch.writes.is_empty() {
            return Some(CommitError::Store(MutantError::PositionNotApplied));
        }
        None
    }
}

/// A checkpoint whose position is kept as an `f64`.
///
/// What a store on a JavaScript platform writes, where every number is one, and
/// what an adapter over an HTTP driver gets from a JSON client that parses every
/// number as a double. It is exact up to `2^53`, so nothing with an ordinary
/// position notices. The typed runner's source pin is a position anywhere up to
/// `i64::MAX` (PS-40), and about one in a thousand survives.
///
/// The first build of the Durable Object projection store refused such a
/// position instead (#453), passed every rule, and could not be used with the
/// runner.
pub(crate) struct FloatPositionStore;

impl Defect for FloatPositionStore {
    const NAME: &'static str = "FloatPositionStore";

    fn checkpoint_for(authority: Authority, position: SequencePosition) -> Checkpoint {
        // The whole defect, spelled as the decimal text a JSON number is:
        // parsed as a double and written back out. Both parses succeed for
        // every position; a failure would leave the position as it was.
        let through = position
            .get()
            .to_string()
            .parse::<f64>()
            .ok()
            .and_then(|double| double.to_string().parse().ok())
            .and_then(SequencePosition::new)
            .unwrap_or(position);
        match authority {
            Authority::Rebuilding => Checkpoint::Rebuilding { through },
            _ => Checkpoint::Live { through },
        }
    }
}

/// `UPDATE checkpoint SET position = ?`, unconditionally.
///
/// What everyone writes, and it is correct until two runners share an id. Under a
/// redeploy where an old pod has not yet exited, the stale runner drags the
/// checkpoint backwards and every event between the two positions is applied a
/// second time — harmless only for projections that happen to be idempotent,
/// which the port offers as an escape hatch rather than requiring.
///
/// The guard this store is missing is what converts that silent double-apply into
/// a reported `CheckpointRegression`.
pub(crate) struct UnconditionalCheckpointStore;

impl Defect for UnconditionalCheckpointStore {
    const NAME: &'static str = "UnconditionalCheckpointStore";

    fn regression(
        recorded: Checkpoint,
        position: SequencePosition,
    ) -> Option<CommitError<MutantError>> {
        // No comparison at all: the write below will overwrite whatever is there.
        let _ = (recorded, position);
        None
    }
}

/// A single-row checkpoint table.
///
/// What a store that has only ever run one projection will write: one row, one
/// position column, no key. Every projection shares it, so the fastest one drags
/// every other one's checkpoint forward and the slower ones skip every event
/// between the two positions — permanently, and with nothing reported.
///
/// It passes every other rule in this family, which is precisely why PS-23 needs
/// a rule of its own.
pub(crate) struct SingleRowCheckpointStore;

impl Defect for SingleRowCheckpointStore {
    const NAME: &'static str = "SingleRowCheckpointStore";

    fn checkpoint_key(id: &ProjectionId) -> String {
        // The schema has one row and no key column, so the id never reaches it.
        let _ = id;
        "checkpoint".to_owned()
    }
}

/// The runbook procedure: clear the table, then update the checkpoint — two
/// statements, and only the first one ran.
///
/// This is what Norvant's night desk executed at 02:46:31 and what the pod's
/// death at 02:46:33 turned into an outage: the rows went, the checkpoint
/// stayed, the runner restarted, read the old checkpoint, resumed *past* it and
/// applied sixty-one events into an empty table while **reporting healthy**
/// (`spec/E2E-CASES.md:458-481`). Nothing about it looks wrong from inside the
/// process that ran it — the deletes committed, the operator saw no error, and
/// the second statement is the one nobody watches.
///
/// It is the shape any adapter reaches for when `reset` is written as two
/// round trips rather than as one unit of work, and it is the reason PS-16's
/// obligation is a *pairing* rather than two obligations that happen to sit
/// beside each other.
pub(crate) struct TwoStatementResetStore;

impl Defect for TwoStatementResetStore {
    const NAME: &'static str = "TwoStatementResetStore";

    fn reset_writes(state: &mut State, batch: &mut MutantBatch<Self>, key: &str) {
        // The whole defect, and it is one line short of the correct step: the
        // caller's deletes are applied and the checkpoint is left exactly where
        // it was. **Delete this method and the rules go green.**
        let _ = key;
        apply(state, batch);
    }
}

/// `DELETE FROM projection_checkpoints` — no `WHERE`.
///
/// The `SqliteProjectionStore::reset()` §4.11 names: truncating the checkpoint
/// table is one statement, it is obviously correct while a store runs one
/// projection, and it stays obviously correct right up to the day a second
/// projection shares the file. Kestrel Cold Chain's does: `van_stock` is rebuilt
/// several times a day across 138 devices, and `fgas_ledger` is a hash chain a
/// regulator already holds and must never be rebuilt at all
/// (`spec/E2E-CASES.md:482-497`).
///
/// It applies the caller's deletes correctly and returns the projection it was
/// asked about to `NeverRun` correctly, so every rule that holds one projection
/// passes it. What it also does is return every *other* projection in the store
/// to `NeverRun`, which the next runner reads as "never built" and rebuilds from
/// an event log that no longer holds the events the ledger was built from.
pub(crate) struct TruncatingResetStore;

impl Defect for TruncatingResetStore {
    const NAME: &'static str = "TruncatingResetStore";

    fn reset_writes(state: &mut State, batch: &mut MutantBatch<Self>, key: &str) {
        apply(state, batch);
        // The whole defect: the statement has no `WHERE`, so the key it was
        // given never reaches it.
        let _ = key;
        state.checkpoints.clear();
    }
}

/// `reset` implemented as `commit(batch, id, FIRST, Live)`.
///
/// The substitute **all six deployment scenarios reached for and all six got
/// wrong** (`RUNBOOK.md:3904-3907`), written into a store rather than typed at a
/// 03:18 prompt. It compiles, it returns `Ok`, the checkpoint moves and the rows
/// go — so every rule asserting that a reset *changed something* passes it, and
/// so does every operator who checks afterwards that the read model is empty.
///
/// What it costs is event 1, permanently and silently: the checkpoint reads back
/// as a position, a runner resumes **strictly after** the position it reads, and
/// nothing anywhere reports that the first event of the rebuild was never
/// applied (`spec/E2E-CASES.md:437-456`).
pub(crate) struct CommitAtFirstResetStore;

impl Defect for CommitAtFirstResetStore {
    const NAME: &'static str = "CommitAtFirstResetStore";

    fn reset_writes(state: &mut State, batch: &mut MutantBatch<Self>, key: &str) {
        apply(state, batch);
        // The whole defect, and it is the *same* line the correct `commit` step
        // writes — which is the point. `reset` here is a commit at the first
        // position wearing another name.
        state.checkpoints.insert(
            key.to_owned(),
            Checkpoint::Live {
                through: SequencePosition::FIRST,
            },
        );
    }
}

/// A protection policy consulted somewhere other than the write path.
///
/// The adapter whose "protected projections" list is enforced in the admin UI,
/// in a wrapper the application calls, or in a code review convention — anywhere
/// except inside `reset`. Its `reset` does the work and reports success, which
/// is what every runbook, migration script and operator holding the store gets.
///
/// PS-18 exists because a policy with no port-level mechanism is bypassed by
/// anyone holding the store, and this is that store: the policy is real,
/// documented and completely absent from the one code path that could enforce
/// it.
pub(crate) struct RefusalAsSuccessStore;

impl Defect for RefusalAsSuccessStore {
    const NAME: &'static str = "RefusalAsSuccessStore";

    fn refusal(
        state: &mut State,
        batch: &mut MutantBatch<Self>,
        protected: bool,
    ) -> Option<ResetError<MutantError>> {
        // The whole defect: the flag is read and discarded, so the reset below
        // proceeds and answers `Ok`.
        let _ = (state, batch, protected);
        None
    }
}

/// A refusal issued **after** the deletes have gone out.
///
/// The mirror-image defect, and the one a rule that stopped at
/// `matches!(err, ResetError::Refused)` would certify: this store deletes first
/// and checks its policy second, so the error it returns is perfectly honest and
/// the read model it returns it over is already gone. An adapter reaches this
/// shape by putting the policy check at the end of a method that begins with the
/// work, or by enforcing it in a trigger that fires after the statement it was
/// meant to prevent.
///
/// The caller is told the reset was refused, believes the ledger is intact, and
/// finds out otherwise the next time anybody reads it.
pub(crate) struct RefusalAfterTheFactStore;

impl Defect for RefusalAfterTheFactStore {
    const NAME: &'static str = "RefusalAfterTheFactStore";

    fn refusal(
        state: &mut State,
        batch: &mut MutantBatch<Self>,
        protected: bool,
    ) -> Option<ResetError<MutantError>> {
        if protected {
            // The whole defect: the caller's deletes are applied and *then* the
            // refusal is returned. The checkpoint is left alone, which is what
            // makes this the honest-looking half — the store really did decline
            // to move it.
            apply(state, batch);
            return Some(ResetError::Refused);
        }
        None
    }
}

/// A missing checkpoint row resolved as `Live { through: FIRST }`.
///
/// The specification names this shape itself, and names it as the *natural* one
/// rather than a contrivance (`spec/SPECIFICATION.md:5759-5775`): an adapter
/// whose `reset` records an explicit `NeverRun` and whose `checkpoint` resolves a
/// missing row with `.unwrap_or(…)` has to put *something* in the `unwrap_or`,
/// and `Live { through: FIRST }` is what an author writes when the checkpoint
/// column is `NOT NULL DEFAULT 1`.
///
/// It satisfies PS-19's MUST verbatim — after a successful reset the row is
/// there and says `NeverRun` — and tells a runner that a read model nobody has
/// ever built is authoritative and already considered through the first
/// position. Every event at that position is then skipped on the first run of
/// every projection the store has never seen.
///
/// # Why this row was withdrawn for a day, and what brought it back
///
/// It was registered, then **withdrawn on 2026-08-14**, because satisfying PS-19
/// verbatim was the whole of what any clause obliged: convicting this store was
/// convicting it of an obligation no sentence stated, which is CF-6's failure in
/// the direction a mutant registry cannot see. What brought it back is a clause,
/// not a re-reading — ADR-0030 minted PS-38, whose second sentence is *"a
/// `ProjectionId` no successful `commit` has named MUST read as
/// `Checkpoint::NeverRun`"* (`spec/SPECIFICATION.md:5924-5940`). This store
/// answers `Live { through: FIRST }` for exactly such an id, so it is
/// non-conformant against a `MUST` that exists rather than against a rule that
/// reached past one. Its conformant neighbour on the same seam is
/// [`AbsentAfterResetStore`](crate::variants::AbsentAfterResetStore).
pub(crate) struct PresumedLiveCheckpointStore;

impl Defect for PresumedLiveCheckpointStore {
    const NAME: &'static str = "PresumedLiveCheckpointStore";

    fn missing_checkpoint() -> Checkpoint {
        // The whole defect, and it is the `unwrap_or` argument: a row that is
        // not there is read as a projection that has been run.
        Checkpoint::Live {
            through: SequencePosition::FIRST,
        }
    }
}

/// A batch `get` that answers from committed state.
///
/// One round trip on the connection the batch is already holding, which is what
/// an adapter author writes and what is perfectly right for every projection
/// that never reads what it wrote. For one that does — a counter, a running
/// total, any read-modify-write — it silently loses every write the batch has
/// not committed yet, and loses most of them exactly when the chunk is largest.
///
/// The specification names this shape for PS-12's rule, and the reason it is
/// worth registering is that nothing about it looks wrong: the batch really is
/// applied at commit, the value really is in the store afterwards, and the only
/// window in which it is invisible is the one the projection is standing in.
pub(crate) struct CommittedReadBatchStore;

impl Defect for CommittedReadBatchStore {
    const NAME: &'static str = "CommittedReadBatchStore";

    fn probe_read_through(state: &State, batch: &MutantBatch<Self>, key: &str) -> Option<u64> {
        // The whole defect: the pending writes are never consulted.
        let _ = batch;
        state.rows.get(key).copied()
    }
}

/// A batch that stages writes with `entry().or_insert(…)`.
///
/// The natural spelling when the batch is thought of as a **dedup buffer**:
/// every key appears once, the first value staged for it wins, and a second
/// write for the same key inside one batch is discarded as a duplicate. Its
/// reads through the batch are entirely honest — it answers with what it staged
/// — so it passes PS-12's rule and fails only the chunked replay.
///
/// What it costs is that a rebuild's answer depends on how the operator chunked
/// it: at one event per chunk every write is the first for its key and the store
/// is correct, and at any larger size every repeat inside a chunk is thrown away.
pub(crate) struct FirstWriteWinsBatchStore;

impl Defect for FirstWriteWinsBatchStore {
    const NAME: &'static str = "FirstWriteWinsBatchStore";

    fn stage_write(batch: &mut MutantBatch<Self>, key: &str, value: u64) {
        // The whole defect, and it is one call: `or_insert` where the correct
        // step writes `insert`.
        batch.writes.entry(key.to_owned()).or_insert(value);
    }
}

/// A rebuild in place, behind one position field.
///
/// The obvious reading of the port, and the only one `Option<SequencePosition>`
/// could express before [`Checkpoint`] had three variants: `Authority` arrives at
/// `commit` and is dropped, so every checkpoint says the rows are authoritative
/// whatever the commit claimed. A reader deciding whether to trust the rows in
/// front of it is told yes over a read model that is half-built, and the
/// dashboard shows the wrong number with nothing anywhere reporting a problem.
///
/// It preserves `NeverRun` for an id it has never seen — its defect is precisely
/// that `Rebuilding` is unrepresentable, not that a missing row reads wrongly —
/// so it does not also fail the rule that asks about an unseen projection, and
/// its declaration stays true.
pub(crate) struct LiveOnlyCheckpointStore;

impl Defect for LiveOnlyCheckpointStore {
    const NAME: &'static str = "LiveOnlyCheckpointStore";

    fn checkpoint_for(authority: Authority, position: SequencePosition) -> Checkpoint {
        // The whole defect: the claim is read and dropped.
        let _ = authority;
        Checkpoint::Live { through: position }
    }
}

/// A checkpoint key column that folds case.
///
/// SQLite's `COLLATE NOCASE` on `projection_id`, Postgres's `citext`, or a
/// nondeterministic ICU collation: the schema an author reaches for when ids
/// "should not depend on capitalisation". `Van_Stock` and `van_stock` are two
/// valid ids (VT-35 folds nothing), and this store files both under one row, so
/// the second projection to commit overwrites the first's checkpoint.
pub(crate) struct CaseFoldingKeyStore;

impl Defect for CaseFoldingKeyStore {
    const NAME: &'static str = "CaseFoldingKeyStore";

    fn checkpoint_key(id: &ProjectionId) -> String {
        // The whole defect: the collation, applied before the key is used.
        id.as_str().to_lowercase()
    }
}

/// A checkpoint key column narrower than the id it is handed.
///
/// `VARCHAR(64)` under a server that truncates rather than refuses, or an
/// adapter that cuts the id to fit a column it sized by guess. Two ids of
/// `MAX_PROJECTION_ID_LEN` bytes that share their first 64 share a checkpoint.
pub(crate) struct TruncatingKeyStore;

impl Defect for TruncatingKeyStore {
    const NAME: &'static str = "TruncatingKeyStore";

    fn checkpoint_key(id: &ProjectionId) -> String {
        // The whole defect: the longest prefix of at most 64 bytes that ends on
        // a char boundary, which is what a character-safe truncation keeps.
        let value = id.as_str();
        value[..value.floor_char_boundary(64)].to_owned()
    }
}

/// A checkpoint key column that cannot hold what is not ASCII.
///
/// A `latin1` or ASCII column behind a lossy client conversion: every character
/// the column cannot represent arrives as `?`. Persian with a non-joiner and
/// Persian with a joiner, or two emoji ZWJ sequences, are each two valid ids
/// that land on one row.
pub(crate) struct AsciiOnlyKeyStore;

impl Defect for AsciiOnlyKeyStore {
    const NAME: &'static str = "AsciiOnlyKeyStore";

    fn checkpoint_key(id: &ProjectionId) -> String {
        // The whole defect: the conversion the column's charset forces.
        id.as_str()
            .chars()
            .map(|c| if c.is_ascii() { c } else { '?' })
            .collect()
    }
}

/// A checkpoint keyed on a slug of the id.
///
/// The adapter that maps the id onto something with a narrower alphabet: a SQL
/// identifier (one table per projection), a file name, an object-store key.
/// Every character outside `[A-Za-z0-9_]` becomes `_`, so `van-stock` and
/// `van_stock` are one projection to it.
pub(crate) struct SluggedKeyStore;

impl Defect for SluggedKeyStore {
    const NAME: &'static str = "SluggedKeyStore";

    fn checkpoint_key(id: &ProjectionId) -> String {
        // The whole defect: an identifier-safe spelling, used as the key.
        id.as_str()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    }
}

/// A checkpoint key compared without its trailing spaces.
///
/// A `CHAR(n)` key column, which stores the id right-padded and compares it
/// padded, a `PAD SPACE` collation, or an adapter that trims the id "to be
/// safe" before binding it. `van_stock` and `van_stock ` are two valid ids
/// (VT-35 trims nothing), and this store files both under one row.
pub(crate) struct TrailingSpaceKeyStore;

impl Defect for TrailingSpaceKeyStore {
    const NAME: &'static str = "TrailingSpaceKeyStore";

    fn checkpoint_key(id: &ProjectionId) -> String {
        // The whole defect: the padding a `CHAR(n)` comparison ignores.
        id.as_str().trim_end_matches(' ').to_owned()
    }
}

/// A checkpoint key column that compares canonically equivalent strings equal.
///
/// A nondeterministic ICU collation on `projection_id`, or an adapter that
/// normalises the id to NFC before binding it. `café` spelled with U+00E9 and
/// `café` spelled `e` + U+0301 render alike and are two valid ids, because
/// VT-35 normalises nothing. The mapping is the one composition PS-39's pair
/// needs, written by hand: a full normaliser would be a new dependency to model
/// a defect one `replace` models.
pub(crate) struct CanonicalEquivalenceKeyStore;

impl Defect for CanonicalEquivalenceKeyStore {
    const NAME: &'static str = "CanonicalEquivalenceKeyStore";

    fn checkpoint_key(id: &ProjectionId) -> String {
        // The whole defect: `e` + U+0301 composed to U+00E9, as NFC would.
        id.as_str().replace("e\u{301}", "\u{e9}")
    }
}

// =====================================================================
// Durability: what a reopen finds
// =====================================================================

/// Keeps every committed row and every checkpoint in process memory.
///
/// An adapter over an in-memory database shared behind one handle — SQLite's
/// `open_in_memory` held in an `Arc` so a second `connect` sees the first's
/// writes, or a write-back cache acknowledged on insert and never flushed. Every
/// handle is a handle onto the same live process, so it passes every rule that
/// reads back through a fresh one, and a reopen finds nothing at all.
pub(crate) struct InMemoryDatabaseStore;

impl Defect for InMemoryDatabaseStore {
    const NAME: &'static str = "InMemoryDatabaseStore";

    fn survive_reopen(state: &mut State) {
        // The whole defect: nothing was ever on the medium.
        *state = State::default();
    }
}

/// A durable checkpoint over a read model held in process memory.
///
/// An adapter whose checkpoint table is in Postgres and whose read model is a
/// process-local map or cache filled at commit time, because the read model is
/// "cheap to rebuild". Before a restart both halves are present, so it passes
/// `commit_is_atomic_with_the_read_model`; after one, the checkpoint claims rows
/// the read model no longer has, and a runner resuming from it never rewrites
/// them.
pub(crate) struct VolatileReadModelStore;

impl Defect for VolatileReadModelStore {
    const NAME: &'static str = "VolatileReadModelStore";

    fn survive_reopen(state: &mut State) {
        // The whole defect: the rows were never on the medium; the
        // checkpoints were.
        state.rows.clear();
    }
}

// =====================================================================
// The wrong fixture
// =====================================================================

/// The correct core, unmutated: what [`NoopProtectFixture`] wraps, so the only
/// defect in that subject is the fixture's.
///
/// Every step keeps the trait's correct body. It is never registered on its
/// own: as a store it is the reference this whole binary mutates, and its
/// name only has to be unique.
pub(crate) struct UnmutatedCore;

impl Defect for UnmutatedCore {
    const NAME: &'static str = "UnmutatedCore";
}

/// A fixture that declares `RESET_REFUSAL` supported and **protects nothing**.
///
/// The store is correct, and protects exactly what it is told to. The defect is
/// the fixture's: `protect_from_reset` is overridden with an empty body, so it
/// never reaches the trait's panic, and the store is never told anything. This
/// is the shape CF-43 names, and the projection family's counterpart of
/// `NoopFaultFixture` one port over.
///
/// # The empty body is load-bearing, and a forgotten override is not the same
/// mistake
///
/// `ProjectionFixture::protect_from_reset`'s provided body panics, and its
/// message names this hazard, so a fixture that declares the capability and
/// forgets the override aborts loudly. The silent case needs an override that is
/// present, honest-looking and empty, and that is what is written below.
///
/// # Why it is plausible
///
/// A fixture author whose store has a protection API declares the capability,
/// writes `protect_from_reset` as an empty `async {}` meaning to fill it in, or
/// protects through a cache local to one handle that the rule's writer never
/// reads. `refused_reset_changes_nothing` rejects it at its first assertion,
/// because a store nobody protected answers `Ok`: the rule reports the mistake
/// rather than certifying it.
#[derive(Debug)]
pub(crate) struct NoopProtectFixture(MutantFixture<UnmutatedCore>);

impl ProjectionFixture for NoopProtectFixture {
    type Store = MutantStore<UnmutatedCore>;

    // `MutantFixture`'s four answers, for its reasons: every rule here must
    // run, so that the only rule this subject fails is the one its defect is in.
    const SECOND_HANDLE: Capability = Capability::SUPPORTED;
    // THE DEFECT, first half: the claim.
    const RESET_REFUSAL: Capability = Capability::SUPPORTED;
    const COMMIT_FAULT: Capability = Capability::SUPPORTED;
    const REOPEN: Capability = Capability::SUPPORTED;

    fn arm_commit_fault(&self) -> impl Future<Output = ()> {
        self.0.arm_commit_fault()
    }

    fn reopen(&self) -> impl Future<Output = Reopened> {
        self.0.reopen()
    }

    // THE DEFECT, second half: an override with an empty body. Not a forgotten
    // override, which reaches the trait's panic and is a different mistake.
    fn protect_from_reset(&self, id: &ProjectionId) -> impl Future<Output = ()> {
        // `let _` rather than an unused parameter, for `NoopFaultFixture`'s
        // reason: what is modelled is a body that forgot to use it.
        let _ = id;
        core::future::ready(())
    }

    fn connect(&self) -> impl Future<Output = Self::Store> {
        self.0.connect()
    }
}

impl ProjectionSubject for NoopProtectFixture {
    const NAME: &'static str = "NoopProtectFixture";

    fn open() -> Self {
        Self(<MutantFixture<UnmutatedCore> as ProjectionSubject>::open())
    }
}

/// A fixture that declares `REOPEN` supported and **does not override**
/// `reopen`.
///
/// The forgotten override, written the way an author would write it: the
/// claim, and nothing else. The provided body answers `Reopened::Nothing`, and
/// the rule's first check after the reopen fails on that answer. It is the
/// projection family's counterpart of `UnarmedFrontierFixture`.
///
/// That check is what this mutant pins, and the read-back assertions could not
/// stand in for it. The store under it is the correct core, whose medium is a
/// cell every handle shares, so a reopen that did nothing still finds the
/// checkpoint and the row: without the check, the rule would certify a claim
/// nothing evaluated. A real store behaves the same way, because a pool that
/// was never drained serves the read-back from the process it was meant to
/// discard.
#[derive(Debug)]
pub(crate) struct UnreopenedProjectionFixture(MutantFixture<UnmutatedCore>);

impl ProjectionFixture for UnreopenedProjectionFixture {
    type Store = MutantStore<UnmutatedCore>;

    // `MutantFixture`'s answers, for its reasons: every rule here must run, so
    // that the only rule this subject fails is the one its defect is in.
    const SECOND_HANDLE: Capability = Capability::SUPPORTED;
    const RESET_REFUSAL: Capability = Capability::SUPPORTED;
    const COMMIT_FAULT: Capability = Capability::SUPPORTED;
    // THE DEFECT: the claim, with `reopen` left to the trait's provided body,
    // which reopens nothing.
    const REOPEN: Capability = Capability::SUPPORTED;

    fn arm_commit_fault(&self) -> impl Future<Output = ()> {
        self.0.arm_commit_fault()
    }

    fn protect_from_reset(&self, id: &ProjectionId) -> impl Future<Output = ()> {
        self.0.protect_from_reset(id)
    }

    fn connect(&self) -> impl Future<Output = Self::Store> {
        self.0.connect()
    }
}

impl ProjectionSubject for UnreopenedProjectionFixture {
    const NAME: &'static str = "UnreopenedProjectionFixture";

    fn open() -> Self {
        Self(<MutantFixture<UnmutatedCore> as ProjectionSubject>::open())
    }
}
