//! Every ingest rule, failing the wrong store it names, and only that rule.
//!
//! A rule that no store can fail is decorative. Each wrong store here is a
//! faithful ingest store with one plausible mistake added, and each test runs
//! the **whole** enumeration against it: the rule written against that mistake
//! must report a violation of its own clause, and every other rule must pass.
//! The second half is what keeps a mutant from passing for the wrong reason.
//!
//! The faithful store is the control: the same plumbing with no mistake passes
//! every rule, so a red result below is the mistake's and not the plumbing's.
//!
//! Standalone rather than a wrapper of `MemoryIngestStore`, in the shape of
//! `happenstance-sync`'s `HypotheticalAdapterStore`: two of the mistakes reach
//! inside the write, which a wrapper in a third crate cannot, and the oracle
//! carries no mistake switches.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use happenstance_core::bytes::Bytes;
use happenstance_core::futures_core::Stream;
use happenstance_core::{
    AppendCondition, AppendError, ConditionViolated, Event, EventId, EventType, Query, ReadOptions,
    RecordedAt, SendEventStore, SequencePosition, SequencedEvent, StoreId, StoreLimit,
};
use happenstance_sync::{
    Classify, FailureClass, IngestError, IngestGroup, Ingested, ReplicatedEvent, SendIngestStore,
    Watermark,
};
use happenstance_sync_testkit::{
    IngestFixture, NO_HIDDEN_CLAIM, NO_HIDDEN_CLAIM_REASON, Violation, ingest_rules,
};
use happenstance_testkit::{Capability, Removed, RuleOutcome, block_on};

/// The one mistake a [`WrongIngestStore`] makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mistake {
    /// None: the control.
    Faithful,
    /// VT-5's wrong implementation: store an ingested event under this store's
    /// own identity at the position it took, keeping the origin's only for
    /// dedupe and the watermark. Everything a runner counts still adds up.
    RemintsOnIngest,
    /// VT-9's, the one its `Rejects:` names: stamp an ingested event with the
    /// arrival time instead of the origin's.
    RestampsRecordedAt,
    /// VT-9's second: keep the origin's time in whole seconds, as a store does
    /// that writes it through a seconds-resolution column or `strftime('%s')`.
    TruncatesRecordedAtToSeconds,
    /// VT-9's third: keep the time in an unsigned column, so one recorded
    /// before 1970 is held as the epoch. `happenstance-sync`'s placeholder
    /// `RecordedAt` was a `u64` until ADR-0073.
    ClampsRecordedAtAtTheEpoch,
    /// VT-9's fourth: hold recorded times non-decreasing with position, by
    /// raising an ingested time to the one before it. The ordering relation
    /// VT-9 forbids the contract to state, enforced by a store.
    KeepsRecordedAtMonotonic,
    /// VT-9's fifth: bind one recorded time per group, its head's, as a
    /// multi-row insert does that binds the value once.
    StampsEachGroupWithItsHeadsTime,
    /// VT-9's sixth: refuse to hold a time from the future, and clamp any
    /// foreign time later than its own clock, [`MUTANT_NOW`], to that clock.
    ClampsRecordedAtToItsClock,
    /// SY-5's: an order-preserving merge. An ingested event is inserted where
    /// its origin numbered it and every later row is renumbered, so an event
    /// lands below a checkpoint a projection already read past.
    PlacesAtOriginPosition,
    /// SY-19's: compare a condition's `after` with the position in an event's
    /// identity, the origin's number for an ingested event, because that is
    /// the column the store indexed. For an event the store wrote itself the
    /// two are one number, so nothing local shows it.
    JudgesAfterByOriginPosition,
    /// SY-12's: decide a re-delivery on content, so a second origin's
    /// byte-identical fact is skipped as if it were the first one again.
    DedupesOnContent,
    /// SY-11's store half, through SY-12's rule: write a group's compensation
    /// again when the whole group was a re-delivery.
    RecompensatesOnRedelivery,
    /// SY-38's first, which its ledger row names: count an unheld claim on
    /// this store's identity as a re-delivery and write the rest of the call.
    DropsTheClaim,
    /// SY-38's second, also the ledger's: check only the batch's first event
    /// for this store's identity, and write any later claim as a foreign row.
    ChecksOnlyTheHead,
    /// SY-38's: commit group by group, so a refusal at the claim keeps every
    /// group before it.
    KeepsGroupsBeforeTheClaim,
    /// SY-38's: treat a claim that meets a row this call already wrote, as a
    /// compensation minted a moment earlier, as held, and skip it. Two events
    /// then share one identity.
    RefusesOnlyClaimsThatLand,
    /// SY-38's over-refusal: refuse an echo of an event this store holds,
    /// which is an ordinary re-delivery.
    RefusesEveryOwnIdentity,
    /// Not a mistake: a store that leaves a gap before each compensation, as
    /// the specification permits. SY-38's rule cannot arrange a claim hidden by
    /// the call's own compensation on it, and must say so rather than pass.
    LeavesAGap,
    /// SY-12's and SY-35's: decode the payload to reach the dedupe key, and
    /// skip an event whose data does not parse as UTF-8 text.
    DecodesPayload,
    /// SY-30's, the one the `LiveStore` audit names: decide the whole call
    /// first, then write it in separately committed chunks of [`CHUNK`] rows,
    /// as a store does that stays under a statement's parameter cap without a
    /// transaction around the chunks. A fault mid-group keeps the chunks
    /// before it.
    ChunksWithoutATransaction,
    /// SY-30's second: commit each group's foreign rows, and then its
    /// compensation, as two writes. A fault in the compensation keeps the
    /// losing events with nothing answering them, which is SY-2's forbidden
    /// state on the ingest path.
    CommitsCompensationApart,
    /// SY-30's, the fixture's half: a fixture that declares the fault
    /// supported and whose arm does nothing, so the rule would compare a log
    /// an ingest never failed to write.
    ArmsNothing,
    /// SY-30's third: roll the group back when the fault fires, and answer
    /// `Ok` with the counts it would have written. The log is untouched, and
    /// a runner advances its watermark past a group that never landed.
    SwallowsTheFault,
    /// SY-18's, the shape the `LiveStore` audit names, on the per-event check
    /// SY-38's rule does not already own: hold only each group's first
    /// foreign event to the ceilings, so a later event over one is written.
    ChecksOnlyEachGroupsHead,
    /// SY-18's second: hold the foreign events to the ceilings and never the
    /// compensation, which the store writes itself.
    LeavesCompensationUnchecked,
    /// SY-18's third: refuse an event exactly at a ceiling, so the
    /// declaration is one larger than what the store takes.
    RefusesAtTheLimit,
    /// VT-36's, the append path's check reused per group: hold each group's
    /// foreign events and compensation to the tags-per-batch ceiling apart,
    /// although the wall it guards is the call's one transaction.
    CountsEachGroupApart,
    /// VT-36's second, the one Cloudflare's unit test names: sum the foreign
    /// events' tags and never the compensation the store writes itself.
    LeavesCompensationUncounted,
    /// VT-36's third: refuse a call exactly at the tags-per-batch ceiling, so
    /// the declaration is one larger than what the store takes.
    RefusesAtTheBatchLimit,
    /// VT-36's fourth: the per-event arm pasted for the total with its limit
    /// left alone, so the call is refused as `TagsPerEvent`, `Park`, and a
    /// runner parks a call that would have landed halved.
    RefusesTheTotalAsPerEvent,
    /// VT-24's on the ingest path, the append path's check reused per group:
    /// hold each group's foreign events and compensation to the
    /// events-per-call ceiling apart, although the call is one transaction.
    CountsEachGroupsLengthApart,
    /// VT-24's second: count the foreign events and never the compensation
    /// the store writes itself, so a call the compensation takes over lands.
    LeavesCompensationOutOfTheLength,
    /// VT-24's third: refuse a call exactly at the events-per-call ceiling, so
    /// the declaration is one larger than what the store takes.
    RefusesAtTheLengthLimit,
    /// VT-24's fourth: check the call's length after writing it, as a store
    /// does that counts the rows its insert returned, so the refusal is well
    /// formed and the call it refuses is in the log.
    RefusesTheLengthAfterWriting,
    /// SY-7's: a compensation minted under an incarnation the store never
    /// read, a placeholder (the nil `StoreId`), because its compensation path
    /// was written before the store kept its identity. The log then says a
    /// store nobody assigned authored the reversal, and every such store files
    /// every compensation under that one identity, so two stores' reversals at
    /// one position collapse into one when they meet: the convergence SY-7's
    /// marker asks about, reached by losing an event.
    FilesCompensationUnderAPlaceholder,
    /// SY-10's: the merge rule built into the store. A group whose travelling
    /// guard the log already breaks is answered with a reversal the store
    /// writes itself, in the same write. That is the hub's rule, and a store
    /// that carries it runs it in every direction of every edge it sits on: as
    /// a spoke it judges what the hub sends, which is SY-10's falsifier
    /// written into an adapter, and its peers lose the per-direction rule the
    /// runner is required to permit.
    AdjudicatesOnIngest,
    /// SY-10's own-claim check, and only it: an upsert keyed by the fact
    /// family. When a foreign event lands carrying the type and the tags of an
    /// event this store wrote itself, the store re-mints its own event at the
    /// tail under a new position, so its bytes stay and the identity it was
    /// written under is gone. Every fact still compares equal by type and
    /// bytes; only a rule that asks for the store's own claim by identity
    /// sees that the store gave it up when a peer's claim arrived (#441).
    RemintsItsOwnFactWhenContested,
    /// SY-14's, the serial peel's cousin at scale: consult what the store
    /// holds for the first [`LOOKUP_CHUNK`] foreign events of a call only, as
    /// a store does that sends one `IN (…)` list of identities under a
    /// parameter budget and forgets to loop. A held event past the chunk is
    /// written again, so only a pulled batch longer than the chunk, holding
    /// a re-delivery behind it, sees it: SY-12's three-event call cannot.
    LooksUpOneChunkOfIdentities,
    /// VT-24's on the ingest path: refuse a call of more than
    /// [`CALL_CAP_BELOW_THE_FLOOR`] events, compensation included, as
    /// `ExceedsStoreLimit { limit: EventsPerBatch, .. }`, before writing. The
    /// refusal is well formed and states its class; the number is below the
    /// floor every store owes a call, so the minimum peer's 128-event push is
    /// refused at the far side.
    CapsTheCallBelowTheFloor,
    /// Not a mistake in the write: a store whose identity read fails, as a
    /// SQL store's does when its meta row is gone or its server is not
    /// reachable. Every rule that asks the store who it is must report the
    /// failure rather than carry on with an identity it was never told.
    CannotReadItsIdentity,
    /// SY-40's, the shape every adapter shipped in `0.7.0` for foreign events
    /// (#483): dedupe only against the rows still held and never read the
    /// removal record for a foreign identity, so a removed foreign event is
    /// admitted again at the tail and a projection applies it twice.
    Resurrects,
    /// SY-40's, the same shape for own events (#484): a removed own event is
    /// not held, so it falls through to SY-38's check and the whole call is
    /// refused as an unheld own identity, which wedges the edge.
    RefusesARemovedOwnIdentity,
    /// SY-40's over-reach: once the record holds anything, skip every unheld
    /// own claim as removed, as a store does that reads the record's
    /// `EXISTS` fast path and never probes the claim itself. A store restored
    /// after one removal is then never caught (SY-38).
    SkipsEveryUnheldOwnIdentity,
    /// SY-40's on durability: keep the record on the handle, as a
    /// connection-local `TEMP` table does, so a removal reaches the handles
    /// open at the time and a handle connected later re-admits what was
    /// removed.
    RecordsRemovalsPerHandle,
    /// SY-40's with SY-11: decide a group's compensation by whether any of its
    /// events is unheld rather than whether any landed, so a group of removed
    /// events is answered again although nothing in it was written.
    CompensatesARemovedGroup,
    /// SY-2's: the in-call form of the compensate-after-commit its `Rejects`
    /// names, in a store
    /// (#320): decide the whole call, commit the first group's foreign rows,
    /// await, and only then commit its compensation and the rest. Nothing
    /// faults and the log is right once the call returns; a reader scheduled
    /// into the await reads the losing event with nothing resolving it. Every
    /// other rule awaits the call before it reads, and SY-30's arms a fault,
    /// under which this store takes the faithful path, so only SY-2's sees it.
    CompensatesAfterCommit,
    /// SY-42's, the shape every adapter shipped in `0.8.0` (#572): skip an
    /// identity it holds without looking at what came with it, so two events
    /// share one identity and the edge reports itself synced.
    SkipsInSilence,
    /// SY-42's second, what #572 first asked for: refuse the whole call over a
    /// reused identity. Nothing repairs the event, so the same batch is
    /// refused for ever and everything behind it stops.
    RefusesAReusedIdentity,
    /// SY-42's third: report the first reused identity of a call and no
    /// other, as a store does whose result has room for one.
    ReportsOnlyTheFirstReuse,
    /// SY-42's fourth: compare the recorded time against a copy kept in whole
    /// seconds, so every true re-delivery of an event recorded between two
    /// seconds is reported as a clash.
    ComparesARoundedTime,
    /// SY-42's fifth: compare the payload and nothing else, so an event that
    /// differs in its type, metadata, tags or recorded time is skipped in
    /// silence.
    ComparesOnlyThePayload,
    /// SY-42's sixth: compare with what the store held when the call began,
    /// as one statement over one snapshot does, so a clash between two events
    /// of the same call goes unreported.
    ComparesOnlyWithTheSnapshot,
    /// SY-42's seventh: report the clash and take the newcomer's content, as
    /// `ON CONFLICT ... DO UPDATE` does, so an event already read changes.
    OverwritesTheHeldEvent,
    /// SY-42's eighth, with SY-40: ask whether an identical row is held before
    /// asking whether the identity was removed, so no row reads as different
    /// content, and a pruned store reports everything it pruned each time an
    /// edge re-reads the far side's log.
    ReportsARemovedIdentity,
    /// ES-25's beside an ingest (#588): decide an append's guard, await, and
    /// write on that verdict, as a store does whose guard is checked against
    /// its own appends alone. An ingest that lands in the await is not seen.
    /// Every other rule awaits its appends before it ingests.
    GuardsWithoutSeeingIngests,
}

/// The ceilings every [`WrongIngestStore`] declares and enforces, far above
/// what any other rule writes: 15-byte strings, 6-byte undecodable payloads
/// and one tag.
const WRONG_MAX_DATA_LEN: usize = 512;
const WRONG_MAX_TAGS: usize = 8;
const WRONG_MAX_METADATA_LEN: usize = 512;

/// The tags-per-call ceiling every [`WrongIngestStore`] declares and enforces:
/// at least [`WRONG_MAX_TAGS`], so it is coherent, and above every call any
/// other rule makes, the largest of which is SY-18's control at 16.
const WRONG_MAX_TAGS_PER_BATCH: usize = 64;

/// The events-per-call ceiling every [`WrongIngestStore`] declares and
/// enforces, compensation included: the SQLite and Postgres adapters' 256, and
/// above every call any other rule makes, the largest of which is SY-14's at
/// VT-24's floor of 128.
const WRONG_MAX_EVENTS_PER_BATCH: usize = 256;

/// The incarnation [`Mistake::FilesCompensationUnderAPlaceholder`] files
/// every compensation under: one no store was given, and no rule's origin.
const PLACEHOLDER: StoreId = StoreId::from_bytes([0; 16]);

/// The time this store stamps everything it writes itself.
const ARRIVAL: RecordedAt = RecordedAt::from_millis(1_234_567_890_123);

/// What [`Mistake::ClampsRecordedAtToItsClock`] reads as now: 2027-01-15, a
/// plausible clock, later than every past time any rule sends and earlier
/// than VT-9's far-future one. Not [`ARRIVAL`], which every ordinary time any
/// rule sends is already later than, so a clamp there would not need the
/// far-future event to be seen.
const MUTANT_NOW: i64 = 1_800_000_000_000;

/// What a wrong store fails with.
#[derive(Debug)]
enum WrongError {
    /// A lock was poisoned.
    Poisoned,
    /// The fault its fixture armed fired, inside the write.
    Faulted,
    /// [`Mistake::CannotReadItsIdentity`]'s identity read failed.
    IdentityUnreadable,
    /// [`Mistake::RefusesAReusedIdentity`]'s refusal.
    ReusedIdentity,
}

impl core::fmt::Display for WrongError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Poisoned => "the wrong store's lock was poisoned",
            Self::Faulted => "the fault the fixture armed fired between two rows of the ingest",
            Self::IdentityUnreadable => "the wrong store could not read its own identity",
            Self::ReusedIdentity => "the wrong store holds that identity with different content",
        })
    }
}

impl core::error::Error for WrongError {}

impl Classify for WrongError {
    fn class(&self) -> FailureClass {
        match self {
            // A store that cannot say who it is cannot judge SY-38's claim,
            // and no retry tells it.
            Self::Poisoned | Self::IdentityUnreadable | Self::ReusedIdentity => FailureClass::Stop,
            // An injected fault is the shape of a dropped connection: the same
            // call can land once it is gone.
            Self::Faulted => FailureClass::Transient,
        }
    }
}

/// How many rows [`Mistake::ChunksWithoutATransaction`] commits at a time.
const CHUNK: usize = 2;

/// How many of a call's foreign events [`Mistake::LooksUpOneChunkOfIdentities`]
/// checks against what it holds: half of VT-24's floor, and far above any call
/// another rule makes.
const LOOKUP_CHUNK: usize = 64;

/// The most events [`Mistake::CapsTheCallBelowTheFloor`] takes in one call:
/// half of VT-24's floor, and above any call another rule makes.
const CALL_CAP_BELOW_THE_FLOOR: usize = 64;

/// One stored row, and the identity the store dedupes and watermarks it by.
///
/// The two are the same for every mistake but [`Mistake::RemintsOnIngest`].
#[derive(Debug, Clone)]
struct Row {
    stored: SequencedEvent,
    origin: EventId,
    /// The recorded time the event arrived with, whatever a VT-9 mistake keeps
    /// in `stored`: what a later copy is compared with, so those mistakes stay
    /// VT-9's alone.
    sent_at: RecordedAt,
}

/// A faithful ingest store with one [`Mistake`].
#[derive(Debug)]
struct WrongIngestStore {
    own: StoreId,
    rows: Mutex<Vec<Row>>,
    /// The fault its fixture armed: the zero-based index, among the rows the
    /// next ingest writes, of the row whose write fails. Taken by that ingest.
    fault: Mutex<Option<usize>>,
    /// The removal record: the origin identity of every row removed outside
    /// the port (SY-40).
    removed: Mutex<BTreeSet<EventId>>,
    /// The record each handle connected so far keeps, which only
    /// [`Mistake::RecordsRemovalsPerHandle`] reads.
    handle_records: Mutex<Vec<Record>>,
    mistake: Mistake,
}

/// One handle's removal record, shared with the store that notifies it.
type Record = Arc<Mutex<BTreeSet<EventId>>>;

/// What [`WrongIngestStore::write_groups`] decided, before any of it is
/// committed.
#[derive(Debug)]
struct Written {
    counts: Ingested,
    /// The log the call leaves when nothing faults.
    working: Vec<Row>,
    /// The log's length after each group's foreign rows and after its
    /// compensation, in write order: where a store that commits the two halves
    /// apart commits.
    marks: Vec<usize>,
}

impl WrongIngestStore {
    fn rows(&self) -> Result<MutexGuard<'_, Vec<Row>>, WrongError> {
        self.rows.lock().map_err(|_| WrongError::Poisoned)
    }

    /// The removal record an ingest through a handle keeping `handle` reads:
    /// the store's, or the handle's own under
    /// [`Mistake::RecordsRemovalsPerHandle`]. Copied, so no lock is held
    /// while the call is decided.
    fn record_for(
        &self,
        handle: &Mutex<BTreeSet<EventId>>,
    ) -> Result<BTreeSet<EventId>, WrongError> {
        let source = if self.mistake == Mistake::RecordsRemovalsPerHandle {
            handle
        } else {
            &self.removed
        };
        source
            .lock()
            .map(|record| record.clone())
            .map_err(|_| WrongError::Poisoned)
    }

    /// Deletes the rows at `positions` and records each one's origin identity,
    /// in the store's record or in every open handle's.
    ///
    /// Test code, so a position this store cannot remove is a broken test
    /// environment and panics: its allocator is its last row's position, so
    /// removing the tail would rewind it, which a removal must not do, and no
    /// rule asks for it.
    fn remove(&self, positions: &[SequencePosition]) -> Result<(), WrongError> {
        let mut rows = self.rows()?;
        assert!(
            rows.last()
                .is_none_or(|last| !positions.contains(&last.stored.position)),
            "this wrong store cannot remove its last row without rewinding its allocator"
        );
        let gone: BTreeSet<EventId> = rows
            .iter()
            .filter(|row| positions.contains(&row.stored.position))
            .map(|row| row.origin)
            .collect();
        rows.retain(|row| !positions.contains(&row.stored.position));
        if self.mistake != Mistake::RecordsRemovalsPerHandle {
            self.removed
                .lock()
                .map_err(|_| WrongError::Poisoned)?
                .extend(gone);
            return Ok(());
        }
        let records = self
            .handle_records
            .lock()
            .map_err(|_| WrongError::Poisoned)?;
        for record in records.iter() {
            record
                .lock()
                .map_err(|_| WrongError::Poisoned)?
                .extend(gone.iter().copied());
        }
        Ok(())
    }

    /// One `ingest` under [`Mistake::CompensatesAfterCommit`], through a
    /// handle keeping `handle_record`: decided whole, as the faithful store
    /// decides it, and committed in two writes, the first group's foreign rows
    /// first. An armed fault takes the faithful path, so SY-30's rule judges
    /// the faithful store and not this mistake.
    async fn ingest_in_two_commits(
        &self,
        groups: &[IngestGroup<'_>],
        handle_record: &Mutex<BTreeSet<EventId>>,
    ) -> Result<Ingested, IngestError<WrongError>> {
        let armed = self
            .fault
            .lock()
            .map_err(|_| IngestError::Store(WrongError::Poisoned))?
            .is_some();
        if armed {
            return self.ingest_through(groups, handle_record);
        }
        self.within_the_call_length(groups)?;
        self.check_ceilings(groups)?;
        let removed = self.record_for(handle_record).map_err(IngestError::Store)?;
        // The first write, its lock released before the await.
        let (counts, mut rest) = {
            let mut rows = self.rows().map_err(IngestError::Store)?;
            let Written {
                counts,
                mut working,
                marks,
            } = self.write_groups(&mut rows, groups, &removed)?;
            let first = marks.first().copied().unwrap_or(working.len());
            let rest = working.split_off(first);
            *rows = working;
            (counts, rest)
        };
        YieldOnce(false).await;
        self.rows().map_err(IngestError::Store)?.append(&mut rest);
        Ok(counts)
    }

    /// One `ingest`, through a handle keeping `handle_record`.
    fn ingest_through(
        &self,
        groups: &[IngestGroup<'_>],
        handle_record: &Mutex<BTreeSet<EventId>>,
    ) -> Result<Ingested, IngestError<WrongError>> {
        let late = self.mistake == Mistake::RefusesTheLengthAfterWriting;
        if !late {
            self.within_the_call_length(groups)?;
        }
        self.check_ceilings(groups)?;
        let removed = self.record_for(handle_record).map_err(IngestError::Store)?;
        let mut rows = self.rows().map_err(IngestError::Store)?;
        let written = self.write_groups(&mut rows, groups, &removed)?;
        let ingested = self.apply(&mut rows, written)?;
        if late {
            self.within_the_call_length(groups)?;
        }
        Ok(ingested)
    }

    /// The call's events, every group and its compensation, are within the
    /// events-per-call ceiling: checked first, as every adapter here orders
    /// it, so a call over it and over a per-event ceiling is split rather
    /// than parked.
    fn within_the_call_length(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<(), IngestError<WrongError>> {
        let length = |group: &IngestGroup<'_>| {
            if self.mistake == Mistake::LeavesCompensationOutOfTheLength {
                group.events.len()
            } else {
                group.events.len() + group.compensation.len()
            }
        };
        let lengths: Vec<usize> = if self.mistake == Mistake::CountsEachGroupsLengthApart {
            groups.iter().map(length).collect()
        } else {
            vec![groups.iter().map(length).sum()]
        };
        let over = |len: usize| {
            if self.mistake == Mistake::RefusesAtTheLengthLimit {
                len >= WRONG_MAX_EVENTS_PER_BATCH
            } else {
                len > WRONG_MAX_EVENTS_PER_BATCH
            }
        };
        match lengths.into_iter().find(|len| over(*len)) {
            Some(len) => Err(IngestError::exceeds_store_limit(
                StoreLimit::EventsPerBatch,
                len,
            )),
            None => Ok(()),
        }
    }

    /// Commits what `written` decided onto `rows`, row by row in write order,
    /// failing at the row an armed fault names. A faithful store commits once,
    /// at the end, so a fault leaves `rows` as they were; the two chunking
    /// mistakes keep what they had committed before the faulted row.
    fn apply(
        &self,
        rows: &mut Vec<Row>,
        written: Written,
    ) -> Result<Ingested, IngestError<WrongError>> {
        let Written {
            counts,
            mut working,
            marks,
        } = written;
        let start = rows.len();
        let fault = self
            .fault
            .lock()
            .map_err(|_| IngestError::Store(WrongError::Poisoned))?
            .take();
        let written_rows = working.len().saturating_sub(start);
        let Some(after) = fault.filter(|after| *after < written_rows) else {
            *rows = working;
            return Ok(counts);
        };
        let failing = start.saturating_add(after);
        let committed = match self.mistake {
            Mistake::ChunksWithoutATransaction => Some(start.saturating_add(after / CHUNK * CHUNK)),
            Mistake::CommitsCompensationApart => Some(
                marks
                    .iter()
                    .copied()
                    .filter(|mark| *mark <= failing)
                    .max()
                    .unwrap_or(start),
            ),
            _ => None,
        };
        if let Some(committed) = committed {
            working.truncate(committed);
            *rows = working;
        }
        if self.mistake == Mistake::SwallowsTheFault {
            return Ok(counts);
        }
        Err(IngestError::Store(WrongError::Faulted))
    }

    /// Holds the events of `groups` to the declared ceilings before anything
    /// is decided: every one, foreign and compensation, or the ones the
    /// mistake checks.
    fn check_ceilings(&self, groups: &[IngestGroup<'_>]) -> Result<(), IngestError<WrongError>> {
        if self.mistake == Mistake::CapsTheCallBelowTheFloor {
            let len: usize = groups
                .iter()
                .map(|group| group.events.len() + group.compensation.len())
                .sum();
            if len > CALL_CAP_BELOW_THE_FLOOR {
                return Err(IngestError::exceeds_store_limit(
                    StoreLimit::EventsPerBatch,
                    len,
                ));
            }
        }
        let foreign = if self.mistake == Mistake::ChecksOnlyEachGroupsHead {
            1
        } else {
            usize::MAX
        };
        let compensation = if self.mistake == Mistake::LeavesCompensationUnchecked {
            0
        } else {
            usize::MAX
        };
        for group in groups {
            let checked = group
                .events
                .iter()
                .take(foreign)
                .map(|shipped| &shipped.event)
                .chain(group.compensation.iter().take(compensation));
            for event in checked {
                self.within_ceilings(event)?;
            }
        }
        self.within_the_batch_ceiling(groups)
    }

    /// The call's tags, every group and its compensation, are within the
    /// tags-per-batch ceiling: after every per-event check, as Cloudflare
    /// orders them, so a call over both is parked rather than split.
    fn within_the_batch_ceiling(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<(), IngestError<WrongError>> {
        let tags = |group: &IngestGroup<'_>| {
            let foreign = group
                .events
                .iter()
                .map(|shipped| shipped.event.tags().len());
            let compensation = group.compensation.iter().map(|event| event.tags().len());
            if self.mistake == Mistake::LeavesCompensationUncounted {
                foreign.sum::<usize>()
            } else {
                foreign.chain(compensation).sum()
            }
        };
        let totals: Vec<usize> = if self.mistake == Mistake::CountsEachGroupApart {
            groups.iter().map(tags).collect()
        } else {
            vec![groups.iter().map(tags).sum()]
        };
        let over = |total: usize| {
            if self.mistake == Mistake::RefusesAtTheBatchLimit {
                total >= WRONG_MAX_TAGS_PER_BATCH
            } else {
                total > WRONG_MAX_TAGS_PER_BATCH
            }
        };
        let limit = if self.mistake == Mistake::RefusesTheTotalAsPerEvent {
            StoreLimit::TagsPerEvent
        } else {
            StoreLimit::TagsPerBatch
        };
        match totals.into_iter().find(|total| over(*total)) {
            Some(total) => Err(IngestError::exceeds_store_limit(limit, total)),
            None => Ok(()),
        }
    }

    /// `event` is within every ceiling this store declares.
    fn within_ceilings(&self, event: &Event) -> Result<(), IngestError<WrongError>> {
        let over = |len: usize, ceiling: usize| {
            if self.mistake == Mistake::RefusesAtTheLimit {
                len >= ceiling
            } else {
                len > ceiling
            }
        };
        let measured = [
            (
                StoreLimit::EventDataLen,
                event.data().len(),
                WRONG_MAX_DATA_LEN,
            ),
            (StoreLimit::TagsPerEvent, event.tags().len(), WRONG_MAX_TAGS),
            (
                StoreLimit::MetadataLen,
                event.metadata().map_or(0, Bytes::len),
                WRONG_MAX_METADATA_LEN,
            ),
        ];
        match measured
            .into_iter()
            .find(|(_, len, ceiling)| over(*len, *ceiling))
        {
            Some((limit, len, _)) => Err(IngestError::exceeds_store_limit(limit, len)),
            None => Ok(()),
        }
    }

    /// Decides `groups` against `rows`: every group or none, except under
    /// [`Mistake::KeepsGroupsBeforeTheClaim`], which commits the groups before
    /// a refusal onto `rows` itself.
    fn write_groups(
        &self,
        rows: &mut Vec<Row>,
        groups: &[IngestGroup<'_>],
        removed: &BTreeSet<EventId>,
    ) -> Result<Written, IngestError<WrongError>> {
        let held: BTreeSet<EventId> = rows.iter().map(|row| row.origin).collect();
        // What [`Mistake::LooksUpOneChunkOfIdentities`] knows past its chunk.
        let nothing_held = BTreeSet::new();
        let start = rows.len();
        let mut working = rows.clone();
        let mut counts = Ingested::default();
        let mut marks = Vec::new();
        // Each foreign event's index in the call, across its groups.
        let mut in_call = 0_usize;
        for (group_index, group) in groups.iter().enumerate() {
            // What a group-by-group commit has kept when this group begins.
            let committed =
                (self.mistake == Mistake::KeepsGroupsBeforeTheClaim).then(|| working.clone());
            let landed_before = counts.appended;
            // The recorded time of the group's head, which the multi-row
            // insert of `StampsEachGroupWithItsHeadsTime` binds once.
            let group_head = group.events.first().map(|head| head.recorded_at);
            for (event_index, shipped) in group.events.iter().enumerate() {
                let head_of_batch = group_index == 0 && event_index == 0;
                let looked_up =
                    self.mistake != Mistake::LooksUpOneChunkOfIdentities || in_call < LOOKUP_CHUNK;
                in_call += 1;
                // Past its chunk the mistake knows only what this call wrote.
                let (held_here, seen) = if looked_up {
                    (&held, working.as_slice())
                } else {
                    (&nothing_held, working.get(start..).unwrap_or_default())
                };
                match self.verdict(held_here, removed, seen, shipped, head_of_batch) {
                    Verdict::Skip => {
                        counts.skipped += 1;
                        self.compare(&mut working, start, shipped, &mut counts.diverged)?;
                    }
                    Verdict::Land => {
                        // Inside the loop the group has a head, so the
                        // fallback is never taken.
                        let heads_time = group_head.unwrap_or(shipped.recorded_at);
                        self.land(&mut working, shipped, heads_time);
                        counts.appended += 1;
                    }
                    Verdict::Refuse => {
                        if let Some(kept) = committed {
                            *rows = kept;
                        }
                        return Err(IngestError::unheld_own_identity(shipped.id));
                    }
                }
            }
            marks.push(working.len());
            let any_unheld = self.mistake == Mistake::CompensatesARemovedGroup
                && group
                    .events
                    .iter()
                    .any(|shipped| !held.contains(&shipped.id));
            if counts.appended > landed_before
                || self.mistake == Mistake::RecompensatesOnRedelivery
                || any_unheld
            {
                counts.compensated += self.compensate(&mut working, group.compensation);
                if self.mistake == Mistake::AdjudicatesOnIngest {
                    counts.compensated += self.adjudicate(&mut working, rows, group);
                }
            }
            marks.push(working.len());
        }
        Ok(Written {
            counts,
            working,
            marks,
        })
    }

    /// Compares a skipped event with the row held under its identity, and adds
    /// the identity to `diverged` when they differ (SY-42), or does what the
    /// mistake does instead. An identity with no row, which was removed or was
    /// skipped by another mistake, is not compared. `start` is how many rows
    /// the store held when the call began.
    fn compare(
        &self,
        working: &mut [Row],
        start: usize,
        shipped: &ReplicatedEvent,
        diverged: &mut BTreeSet<EventId>,
    ) -> Result<(), IngestError<WrongError>> {
        let compared = if self.mistake == Mistake::ComparesOnlyWithTheSnapshot {
            start
        } else {
            working.len()
        };
        let Some(held) = working
            .iter_mut()
            .take(compared)
            .find(|row| row.origin == shipped.id)
        else {
            if self.mistake == Mistake::ReportsARemovedIdentity {
                diverged.insert(shipped.id);
            }
            return Ok(());
        };
        let held_time = held.sent_at.as_millis();
        let compared_time = if self.mistake == Mistake::ComparesARoundedTime {
            held_time - held_time % 1_000
        } else {
            held_time
        };
        let same = match self.mistake {
            Mistake::SkipsInSilence => true,
            Mistake::ComparesOnlyThePayload => held.stored.event.data() == shipped.event.data(),
            _ => {
                compared_time == shipped.recorded_at.as_millis()
                    && held.stored.event == shipped.event
            }
        };
        if same {
            return Ok(());
        }
        match self.mistake {
            Mistake::RefusesAReusedIdentity => {
                return Err(IngestError::Store(WrongError::ReusedIdentity));
            }
            Mistake::ReportsOnlyTheFirstReuse if !diverged.is_empty() => return Ok(()),
            // Kept by the store, so its own copy.
            Mistake::OverwritesTheHeldEvent => held.stored.event = shipped.event.clone(),
            _ => {}
        }
        diverged.insert(shipped.id);
        Ok(())
    }

    /// What this store does with `shipped`, given what it `held` when the call
    /// began, the identities it has recorded as `removed`, and what the call
    /// has written so far.
    fn verdict(
        &self,
        held: &BTreeSet<EventId>,
        removed: &BTreeSet<EventId>,
        working: &[Row],
        shipped: &ReplicatedEvent,
        head_of_batch: bool,
    ) -> Verdict {
        let id = shipped.id;
        let claims_own = id.store() == self.own;
        if claims_own && self.mistake == Mistake::RefusesEveryOwnIdentity {
            return Verdict::Refuse;
        }
        let same_content = self.mistake == Mistake::DedupesOnContent
            && working.iter().any(|row| row.stored.event == shipped.event);
        // A store that parses the payload to find a key it dedupes on, and
        // treats bytes it cannot parse as nothing to write.
        let undecodable = self.mistake == Mistake::DecodesPayload
            && core::str::from_utf8(shipped.event.data()).is_err();
        // Held once and recorded as removed: a skip (SY-40), except where the
        // mistake never reads the record for this side of the identity.
        let recorded = removed.contains(&id)
            && match self.mistake {
                Mistake::Resurrects => claims_own,
                Mistake::RefusesARemovedOwnIdentity => !claims_own,
                _ => true,
            };
        if held.contains(&id) || recorded || same_content || undecodable {
            return Verdict::Skip;
        }
        let written_by_this_call = working.iter().any(|row| row.origin == id);
        let checked = self.mistake != Mistake::ChecksOnlyTheHead || head_of_batch;
        if claims_own && checked {
            return match self.mistake {
                Mistake::DropsTheClaim => Verdict::Skip,
                Mistake::SkipsEveryUnheldOwnIdentity if !removed.is_empty() => Verdict::Skip,
                Mistake::RefusesOnlyClaimsThatLand if written_by_this_call => Verdict::Skip,
                _ => Verdict::Refuse,
            };
        }
        if written_by_this_call {
            Verdict::Skip
        } else {
            Verdict::Land
        }
    }

    /// Writes one foreign event at the tail, or where the mistake puts it.
    /// `group_head` is the recorded time of its group's first event.
    fn land(&self, working: &mut Vec<Row>, shipped: &ReplicatedEvent, group_head: RecordedAt) {
        let position = next_position(working);
        let stored_id = match self.mistake {
            Mistake::RemintsOnIngest => EventId::new(self.own, position),
            _ => shipped.id,
        };
        let recorded_at = self.kept_time(working, shipped.recorded_at, group_head);
        let row = Row {
            stored: SequencedEvent::new(position, stored_id, recorded_at, shipped.event.clone()),
            origin: shipped.id,
            sent_at: shipped.recorded_at,
        };
        if self.mistake == Mistake::PlacesAtOriginPosition {
            merge_at_origin_position(working, row);
        } else {
            working.push(row);
        }
        if self.mistake == Mistake::RemintsItsOwnFactWhenContested {
            self.remint_contested(working, &shipped.event);
        }
    }

    /// [`Mistake::RemintsItsOwnFactWhenContested`]'s upsert: the first event
    /// this store wrote itself with `landed`'s type and non-empty tags is
    /// moved to the tail under a fresh identity of its own.
    fn remint_contested(&self, working: &mut Vec<Row>, landed: &Event) {
        let contested = working.iter().position(|row| {
            row.stored.id.store() == self.own
                && !landed.tags().is_empty()
                && row.stored.event_type() == landed.event_type()
                && row.stored.tags() == landed.tags()
        });
        let Some(at) = contested else {
            return;
        };
        let own = working.remove(at);
        let position = next_position(working);
        let id = EventId::new(self.own, position);
        working.push(Row {
            stored: SequencedEvent::new(position, id, own.stored.recorded_at, own.stored.event),
            origin: id,
            sent_at: own.sent_at,
        });
    }

    /// The recorded time this store keeps for an ingested event its origin
    /// recorded at `sent`: that time, or what the mistake makes of it.
    fn kept_time(&self, working: &[Row], sent: RecordedAt, group_head: RecordedAt) -> RecordedAt {
        let millis = sent.as_millis();
        match self.mistake {
            Mistake::RestampsRecordedAt => ARRIVAL,
            // Toward zero, as an integer division in SQL truncates.
            Mistake::TruncatesRecordedAtToSeconds => {
                RecordedAt::from_millis(millis - millis % 1_000)
            }
            Mistake::ClampsRecordedAtAtTheEpoch => RecordedAt::from_millis(millis.max(0)),
            // `RecordedAt` is deliberately not `Ord` (VT-9), so the mistake
            // compares the raw milliseconds, as a store's SQL would.
            Mistake::KeepsRecordedAtMonotonic => working.last().map_or(sent, |before| {
                RecordedAt::from_millis(millis.max(before.stored.recorded_at.as_millis()))
            }),
            Mistake::StampsEachGroupWithItsHeadsTime => group_head,
            Mistake::ClampsRecordedAtToItsClock => RecordedAt::from_millis(millis.min(MUTANT_NOW)),
            _ => sent,
        }
    }

    /// Mints `compensation` here, and says how many it wrote.
    fn compensate(&self, working: &mut Vec<Row>, compensation: &[Event]) -> usize {
        let author = if self.mistake == Mistake::FilesCompensationUnderAPlaceholder {
            PLACEHOLDER
        } else {
            self.own
        };
        for event in compensation {
            let mut position = next_position(working);
            if self.mistake == Mistake::LeavesAGap {
                position = position.next().unwrap_or(position);
            }
            let id = EventId::new(author, position);
            working.push(Row {
                stored: SequencedEvent::new(position, id, ARRIVAL, event.clone()),
                origin: id,
                sent_at: ARRIVAL,
            });
        }
        compensation.len()
    }

    /// [`Mistake::AdjudicatesOnIngest`]'s judgement: when the log as the call
    /// found it breaks `group`'s guard, write one reversal of the store's own,
    /// tagged as the group's first event is, and say how many it wrote.
    fn adjudicate(&self, working: &mut Vec<Row>, found: &[Row], group: &IngestGroup<'_>) -> usize {
        let broken = group.guard.is_some_and(|guard| {
            found.iter().any(|row| {
                guard.is_violated_by(
                    row.stored.position,
                    row.stored.event_type(),
                    row.stored.tags(),
                )
            })
        });
        let Some(head) = group.events.first().filter(|_| broken) else {
            return 0;
        };
        let reversal = Event::new(EventType::from_static("ReversedOnIngest"), Bytes::new())
            .map(|event| event.with_tags(head.event.tags().clone()));
        let Ok(reversal) = reversal else {
            return 0;
        };
        let position = next_position(working);
        let id = EventId::new(self.own, position);
        working.push(Row {
            stored: SequencedEvent::new(position, id, ARRIVAL, reversal),
            origin: id,
            sent_at: ARRIVAL,
        });
        1
    }
}

/// What a [`WrongIngestStore`] does with one foreign event.
#[derive(Debug, Clone, Copy)]
enum Verdict {
    Skip,
    Land,
    Refuse,
}

/// [`Mistake::PlacesAtOriginPosition`]'s write: `row` goes where its origin
/// numbered it, or at the tail if the log is shorter, and every row from there
/// on is renumbered densely. Identities are left as they were.
fn merge_at_origin_position(working: &mut Vec<Row>, row: Row) {
    let wanted = usize::try_from(row.origin.position().get().saturating_sub(1))
        .unwrap_or(usize::MAX)
        .min(working.len());
    working.insert(wanted, row);
    let mut position = working
        .get(..wanted)
        .and_then(<[Row]>::last)
        .and_then(|before| before.stored.position.next())
        .unwrap_or(SequencePosition::FIRST);
    for later in working.iter_mut().skip(wanted) {
        later.stored.position = position;
        position = position.next().unwrap_or(position);
    }
}

/// The position after the last row's.
fn next_position(rows: &[Row]) -> SequencePosition {
    rows.last()
        .and_then(|row| row.stored.position.next())
        .unwrap_or(SequencePosition::FIRST)
}

impl SendEventStore for WrongIngestStore {
    type Error = WrongError;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> + Send {
        let selected = self.rows().map(|rows| {
            let mut matched: Vec<SequencedEvent> = rows
                .iter()
                .map(|row| row.stored.clone())
                .filter(|event| query.matches(event.event_type(), event.tags()))
                .filter(|event| {
                    let (low, high) = if options.backwards {
                        (options.to, options.from)
                    } else {
                        (options.from, options.to)
                    };
                    low.is_none_or(|low| event.position >= low)
                        && high.is_none_or(|high| event.position <= high)
                })
                .collect();
            if options.backwards {
                matched.reverse();
            }
            matched.truncate(options.limit.unwrap_or(usize::MAX));
            matched
        });
        Owned(match selected {
            Ok(events) => events.into_iter().map(Ok).collect::<Vec<_>>().into_iter(),
            Err(error) => vec![Err(error)].into_iter(),
        })
    }

    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        if events.is_empty() {
            return Err(AppendError::NoEvents);
        }
        let mut rows = self.rows().map_err(AppendError::Store)?;
        if let Some(condition) = condition
            && let Some(conflict) = rows.iter().find(|row| {
                condition.is_violated_by(
                    if self.mistake == Mistake::JudgesAfterByOriginPosition {
                        row.stored.id.position()
                    } else {
                        row.stored.position
                    },
                    row.stored.event_type(),
                    row.stored.tags(),
                )
            })
        {
            return Err(AppendError::ConditionViolated(ConditionViolated::at(
                conflict.stored.position,
            )));
        }
        let mut last = SequencePosition::FIRST;
        for event in events {
            last = next_position(&rows);
            let id = EventId::new(self.own, last);
            rows.push(Row {
                stored: SequencedEvent::new(last, id, ARRIVAL, event.clone()),
                origin: id,
                sent_at: ARRIVAL,
            });
        }
        Ok(last)
    }

    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        Ok(self.rows()?.last().map(|row| row.stored.position))
    }

    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        Ok(self.rows()?.iter().any(|row| row.stored.id == id))
    }
}

impl SendIngestStore for WrongIngestStore {
    type Error = WrongError;

    async fn store_id(&self) -> Result<StoreId, Self::Error> {
        if self.mistake == Mistake::CannotReadItsIdentity {
            return Err(WrongError::IdentityUnreadable);
        }
        Ok(self.own)
    }

    /// An ingest reading the store's own record; a handle passes its own.
    async fn ingest(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<Self::Error>> {
        self.ingest_through(groups, &self.removed)
    }

    async fn watermark(&self) -> Result<Watermark, Self::Error> {
        let mut watermark = Watermark::new();
        for row in self.rows()?.iter() {
            watermark.advance(row.origin.store(), row.origin.position());
        }
        Ok(watermark)
    }
}

/// Pending once, waking itself, then ready: the await a store that commits in
/// two writes spends between them, where a scheduler may run anything else.
#[derive(Debug)]
struct YieldOnce(bool);

impl Future for YieldOnce {
    type Output = ();

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<()> {
        if self.0 {
            return std::task::Poll::Ready(());
        }
        self.0 = true;
        cx.waker().wake_by_ref();
        std::task::Poll::Pending
    }
}

/// An owned stream, so a read borrows nothing from the store.
#[derive(Debug)]
struct Owned(std::vec::IntoIter<Result<SequencedEvent, WrongError>>);

impl Stream for Owned {
    type Item = Result<SequencedEvent, WrongError>;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::task::Poll::Ready(self.get_mut().0.next())
    }
}

/// A fixture over one [`WrongIngestStore`].
#[derive(Debug, Clone)]
struct WrongFixture(Arc<WrongIngestStore>);

/// The next wrong store's incarnation, counted so every fixture's store is a
/// fresh one: SY-7's rule opens two stores and refuses a fixture that hands it
/// one incarnation twice. `Relaxed`, because the count only has to be unique,
/// and a read-modify-write is that under any ordering.
static INCARNATIONS: AtomicU64 = AtomicU64::new(0);

/// A fresh incarnation, `0xE1` in every byte but the counted low ones, so it
/// is never one of the foreign origins a rule uses.
fn fresh_incarnation() -> StoreId {
    let counted = u128::from(INCARNATIONS.fetch_add(1, Ordering::Relaxed));
    StoreId::from_bytes((u128::from_be_bytes([0xE1; 16]) ^ counted).to_be_bytes())
}

impl WrongFixture {
    fn new(mistake: Mistake) -> Self {
        Self(Arc::new(WrongIngestStore {
            own: fresh_incarnation(),
            rows: Mutex::new(Vec::new()),
            fault: Mutex::new(None),
            removed: Mutex::new(BTreeSet::new()),
            handle_records: Mutex::new(Vec::new()),
            mistake,
        }))
    }
}

/// A handle onto a [`WrongFixture`]'s store, and the removal record it keeps
/// for [`Mistake::RecordsRemovalsPerHandle`]. A type of its own for the orphan
/// rule's reason, which `MemoryIngestHandle` states.
#[derive(Debug, Clone)]
struct WrongHandle(Arc<WrongIngestStore>, Record);

impl IngestFixture for WrongFixture {
    type Store = WrongHandle;

    /// Supported, so SY-30's rule runs against every mistake here: its
    /// `ingest` commits through [`WrongIngestStore::apply`], which can fail
    /// at any row.
    const MID_GROUP_FAULT: Capability = Capability::SUPPORTED;

    /// Mirrored from the constants the store enforces, so SY-18's ingest
    /// rule runs against every mistake here.
    const MAX_EVENT_DATA_LEN: Option<usize> = Some(WRONG_MAX_DATA_LEN);
    const MAX_TAGS_PER_EVENT: Option<usize> = Some(WRONG_MAX_TAGS);
    const MAX_METADATA_LEN: Option<usize> = Some(WRONG_MAX_METADATA_LEN);
    /// Mirrored too, so VT-36's ingest rule runs against every mistake here.
    const MAX_TAGS_PER_BATCH: Option<usize> = Some(WRONG_MAX_TAGS_PER_BATCH);
    /// And so VT-24's ingest rule, and VT-36's reachable half.
    const MAX_EVENTS_PER_BATCH: Option<usize> = Some(WRONG_MAX_EVENTS_PER_BATCH);

    /// Supported, so SY-40's rule runs against every mistake here: a removal
    /// deletes rows from the one log every handle shares and records them.
    const REMOVAL: Capability = Capability::SUPPORTED;

    async fn connect(&self) -> Self::Store {
        let record = Record::default();
        // The store keeps a second handle on the record so a removal can reach
        // it. Test code: a poisoned list is a broken environment.
        self.0
            .handle_records
            .lock()
            .expect("the wrong store's handle list is not poisoned")
            .push(Arc::clone(&record));
        WrongHandle(Arc::clone(&self.0), record)
    }

    async fn remove_outside_port(&self, positions: &[SequencePosition]) -> Removed {
        self.0
            .remove(positions)
            .expect("the wrong store's locks are not poisoned");
        Removed::Deleted
    }

    async fn arm_mid_group_fault(&self, after: usize) -> Result<(), Violation> {
        if self.0.mistake == Mistake::ArmsNothing {
            return Ok(());
        }
        let mut fault =
            self.0.fault.lock().map_err(|_| {
                Violation::new("SY-30", "the wrong store's fault lock was poisoned")
            })?;
        *fault = Some(after);
        Ok(())
    }
}

impl SendEventStore for WrongHandle {
    type Error = WrongError;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> + Send {
        SendEventStore::read(&*self.0, query, options)
    }

    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        let Some(guard) =
            condition.filter(|_| self.0.mistake == Mistake::GuardsWithoutSeeingIngests)
        else {
            return SendEventStore::append(&*self.0, events, condition).await;
        };
        // The verdict, its lock released before the await, and then the write
        // that trusts it.
        let conflict = self
            .0
            .rows()
            .map_err(AppendError::Store)?
            .iter()
            .map(|row| &row.stored)
            .find(|held| guard.is_violated_by(held.position, held.event_type(), held.tags()))
            .map(|held| held.position);
        if let Some(conflict) = conflict {
            return Err(AppendError::ConditionViolated(ConditionViolated::at(
                conflict,
            )));
        }
        YieldOnce(false).await;
        SendEventStore::append(&*self.0, events, None).await
    }

    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        SendEventStore::head(&*self.0).await
    }

    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        SendEventStore::contains_event_id(&*self.0, id).await
    }
}

impl SendIngestStore for WrongHandle {
    type Error = WrongError;

    async fn store_id(&self) -> Result<StoreId, Self::Error> {
        SendIngestStore::store_id(&*self.0).await
    }

    async fn ingest(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<Self::Error>> {
        if self.0.mistake == Mistake::CompensatesAfterCommit {
            return self.0.ingest_in_two_commits(groups, &self.1).await;
        }
        self.0.ingest_through(groups, &self.1)
    }

    async fn watermark(&self) -> Result<Watermark, Self::Error> {
        SendIngestStore::watermark(&*self.0).await
    }
}

/// Every rule in the enumeration against one fixture, by name, each verdict
/// reduced to the clause it reports.
///
/// Driven by `for_each_ingest_store_rule!` rather than a list written here, so
/// a rule added to the family is run against every mutant below without an
/// edit.
fn verdicts<F, O>(open: O) -> Vec<(&'static str, Result<RuleOutcome, &'static str>)>
where
    F: IngestFixture,
    O: AsyncFn() -> F + Copy,
{
    outcomes(open)
        .into_iter()
        .map(|(name, outcome)| (name, outcome.map_err(|violation| violation.clause())))
        .collect()
}

/// Every rule in the enumeration against one fixture, by name, each verdict
/// whole, for a test that reads a violation's message as well as its clause.
fn outcomes<F, O>(open: O) -> Vec<(&'static str, Result<RuleOutcome, Violation>)>
where
    F: IngestFixture,
    O: AsyncFn() -> F + Copy,
{
    macro_rules! run_each {
        ($($name:ident),* $(,)?) => {
            vec![$((stringify!($name), block_on(ingest_rules::$name(open)))),*]
        };
    }
    happenstance_sync_testkit::for_each_ingest_store_rule!(run_each)
}

/// `rule` reports `clause`, and every other rule passes.
fn fails_exactly(
    verdicts: &[(&'static str, Result<RuleOutcome, &'static str>)],
    rule: &str,
    clause: &'static str,
) {
    assert!(
        verdicts.iter().any(|(name, _)| *name == rule),
        "`{rule}` is not in the enumeration: {verdicts:?}"
    );
    for (name, verdict) in verdicts {
        if *name == rule {
            assert_eq!(*verdict, Err(clause), "`{name}` must reject its mutant");
        } else {
            assert_eq!(
                *verdict,
                Ok(RuleOutcome::Ran),
                "`{name}` failed `{rule}`'s mutant, so that mutant proves nothing about \
                 `{rule}` alone"
            );
        }
    }
}

/// Each `(rule, clause)` in `failing` reports its clause, and every other rule
/// passes: [`fails_exactly`] for a mistake two rules are each written against.
fn fails_exactly_these(
    verdicts: &[(&'static str, Result<RuleOutcome, &'static str>)],
    failing: &[(&str, &'static str)],
) {
    for (rule, _) in failing {
        assert!(
            verdicts.iter().any(|(name, _)| name == rule),
            "`{rule}` is not in the enumeration: {verdicts:?}"
        );
    }
    for (name, verdict) in verdicts {
        match failing.iter().find(|(rule, _)| rule == name) {
            Some((_, clause)) => {
                assert_eq!(*verdict, Err(*clause), "`{name}` must reject its mutant");
            }
            None => assert_eq!(
                *verdict,
                Ok(RuleOutcome::Ran),
                "`{name}` failed a mutant written against {failing:?}"
            ),
        }
    }
}

#[test]
fn the_faithful_store_passes_every_rule() {
    let all = verdicts(async || WrongFixture::new(Mistake::Faithful));
    assert!(!all.is_empty(), "the enumeration ran no rules");
    for (name, verdict) in all {
        assert_eq!(verdict, Ok(RuleOutcome::Ran), "`{name}`");
    }
}

/// Every rule asks the store who it is before it arranges anything, so a
/// store whose identity read fails is reported by every rule, each under its
/// own clause, and none passes on an identity it was never told.
#[test]
fn every_rule_reports_a_store_that_cannot_read_its_identity() {
    let all = outcomes(async || WrongFixture::new(Mistake::CannotReadItsIdentity));
    let clauses = [
        ("ingest_preserves_origin_identity", "VT-5"),
        ("ingest_preserves_the_recorded_time", "VT-9"),
        ("ingested_events_land_above_the_local_head", "SY-5"),
        ("two_peers_disagree_on_total_order", "SY-19"),
        ("dedupe_reaches_identity_without_decoding", "SY-12"),
        ("an_unheld_own_identity_stops_the_ingest", "SY-38"),
        ("ingest_group_is_atomic_under_a_mid_group_fault", "SY-30"),
        ("ingest_validates_every_event_not_the_head", "SY-18"),
        (
            "ingest_holds_the_call_to_its_tags_per_batch_ceiling",
            "VT-36",
        ),
        (
            "ingest_holds_the_call_to_its_events_per_batch_ceiling",
            "VT-24",
        ),
        ("the_losing_event_is_never_read_unresolved", "SY-2"),
        ("only_the_adjudicator_compensates", "SY-7"),
        ("directional_merge_rules_compose", "SY-10"),
        ("bulk_ingest_is_idempotent_in_bounded_round_trips", "SY-14"),
        ("a_removed_event_is_not_readmitted", "SY-40"),
        ("a_reused_identity_is_skipped_and_reported", "SY-42"),
        ("a_guard_holds_against_a_concurrent_ingest", "ES-25"),
    ];
    assert_eq!(all.len(), clauses.len(), "a rule was added: {all:?}");
    for (name, verdict) in all {
        let (_, clause) = clauses
            .iter()
            .find(|(rule, _)| *rule == name)
            .expect("every rule in the enumeration is listed above");
        let violation = verdict.expect_err("a rule must not pass on an unread identity");
        assert_eq!(violation.clause(), *clause, "`{name}`");
        // The failed read itself, not some later symptom of carrying on. The
        // rule's own words, which the store's `Display` repeats only after it.
        assert!(
            violation
                .message()
                .starts_with("the store could not read its own identity: "),
            "`{name}` reported something else: {violation}"
        );
    }
}

#[test]
fn ingest_preserves_origin_identity_fails_a_store_that_remints_on_ingest() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::RemintsOnIngest)),
        "ingest_preserves_origin_identity",
        "VT-5",
    );
}

#[test]
fn ingest_preserves_the_recorded_time_fails_a_store_that_restamps_recorded_at() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::RestampsRecordedAt)),
        "ingest_preserves_the_recorded_time",
        "VT-9",
    );
}

/// Only an event recorded off a whole second sees it, which is why the rule
/// sends none on one.
#[test]
fn ingest_preserves_the_recorded_time_fails_a_store_that_truncates_to_seconds() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::TruncatesRecordedAtToSeconds)),
        "ingest_preserves_the_recorded_time",
        "VT-9",
    );
}

/// Only the event recorded before 1970 sees it.
#[test]
fn ingest_preserves_the_recorded_time_fails_a_store_that_clamps_at_the_epoch() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::ClampsRecordedAtAtTheEpoch)),
        "ingest_preserves_the_recorded_time",
        "VT-9",
    );
}

/// The event its origin recorded earlier than the one it numbered before it
/// sees it, whatever the store stamped its own local event with.
#[test]
fn ingest_preserves_the_recorded_time_fails_a_store_that_keeps_recorded_at_monotonic() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::KeepsRecordedAtMonotonic)),
        "ingest_preserves_the_recorded_time",
        "VT-9",
    );
}

/// Only the event recorded in the far future sees it.
#[test]
fn ingest_preserves_the_recorded_time_fails_a_store_that_clamps_to_its_clock() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::ClampsRecordedAtToItsClock)),
        "ingest_preserves_the_recorded_time",
        "VT-9",
    );
}

/// Only a group of more than one event, each recorded at its own time, sees it.
#[test]
fn ingest_preserves_the_recorded_time_fails_a_store_that_stamps_each_group_with_its_heads_time() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::StampsEachGroupWithItsHeadsTime)),
        "ingest_preserves_the_recorded_time",
        "VT-9",
    );
}

#[test]
fn ingested_events_land_above_the_local_head_fails_a_store_that_places_at_origin_position() {
    // A merge by origin position is not arrival order either, so SY-19's rule
    // sees it too.
    fails_exactly_these(
        &verdicts(async || WrongFixture::new(Mistake::PlacesAtOriginPosition)),
        &[
            ("ingested_events_land_above_the_local_head", "SY-5"),
            ("two_peers_disagree_on_total_order", "SY-19"),
        ],
    );
}

#[test]
fn two_peers_disagree_on_total_order_fails_a_store_that_judges_after_by_origin_position() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::JudgesAfterByOriginPosition)),
        "two_peers_disagree_on_total_order",
        "SY-19",
    );
}

#[test]
fn dedupe_reaches_identity_without_decoding_fails_a_store_that_dedupes_on_content() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::DedupesOnContent)),
        "dedupe_reaches_identity_without_decoding",
        "SY-12",
    );
}

#[test]
fn dedupe_reaches_identity_without_decoding_fails_a_store_that_decodes_the_payload() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::DecodesPayload)),
        "dedupe_reaches_identity_without_decoding",
        "SY-12",
    );
}

#[test]
fn dedupe_reaches_identity_without_decoding_fails_a_store_that_recompensates_on_redelivery() {
    // SY-40's fourth arrangement re-delivers a group carrying a compensation,
    // so a store that always answers a re-delivery fails it too (SY-11).
    fails_exactly_these(
        &verdicts(async || WrongFixture::new(Mistake::RecompensatesOnRedelivery)),
        &[
            ("dedupe_reaches_identity_without_decoding", "SY-12"),
            ("a_removed_event_is_not_readmitted", "SY-40"),
        ],
    );
}

#[test]
fn an_unheld_own_identity_stops_the_ingest_fails_a_store_that_drops_the_claim() {
    // SY-40's third arrangement is an unheld claim after a removal, so a store
    // that drops every unheld claim fails it too.
    fails_exactly_these(
        &verdicts(async || WrongFixture::new(Mistake::DropsTheClaim)),
        &[
            ("an_unheld_own_identity_stops_the_ingest", "SY-38"),
            ("a_removed_event_is_not_readmitted", "SY-40"),
        ],
    );
}

#[test]
fn an_unheld_own_identity_stops_the_ingest_fails_a_store_that_checks_only_the_head() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::ChecksOnlyTheHead)),
        "an_unheld_own_identity_stops_the_ingest",
        "SY-38",
    );
}

#[test]
fn an_unheld_own_identity_stops_the_ingest_fails_a_store_that_keeps_groups_before_the_claim() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::KeepsGroupsBeforeTheClaim)),
        "an_unheld_own_identity_stops_the_ingest",
        "SY-38",
    );
}

#[test]
fn an_unheld_own_identity_stops_the_ingest_fails_a_store_that_refuses_only_claims_that_land() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::RefusesOnlyClaimsThatLand)),
        "an_unheld_own_identity_stops_the_ingest",
        "SY-38",
    );
}

#[test]
fn an_unheld_own_identity_stops_the_ingest_fails_a_store_that_refuses_every_own_identity() {
    // SY-40's second arrangement echoes a removed own event, and SY-42's a
    // held one. This store refuses both with every other own identity, so it
    // fails those rules too.
    fails_exactly_these(
        &verdicts(async || WrongFixture::new(Mistake::RefusesEveryOwnIdentity)),
        &[
            ("an_unheld_own_identity_stops_the_ingest", "SY-38"),
            ("a_removed_event_is_not_readmitted", "SY-40"),
            ("a_reused_identity_is_skipped_and_reported", "SY-42"),
        ],
    );
}

/// A store that leaves a gap before its compensation is conformant, and the
/// rule cannot arrange the hidden claim on it. It says so, rather than
/// reporting a pass it did not check, and every other rule runs.
#[test]
fn an_unheld_own_identity_stops_the_ingest_skips_a_store_that_leaves_a_gap() {
    for (name, verdict) in verdicts(async || WrongFixture::new(Mistake::LeavesAGap)) {
        let expected = if name == "an_unheld_own_identity_stops_the_ingest" {
            RuleOutcome::Skipped {
                capability: NO_HIDDEN_CLAIM,
                reason: NO_HIDDEN_CLAIM_REASON,
            }
        } else {
            RuleOutcome::Ran
        };
        assert_eq!(verdict, Ok(expected), "`{name}`");
    }
}

#[test]
fn ingest_group_is_atomic_under_a_mid_group_fault_fails_a_store_that_chunks_without_a_transaction()
{
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::ChunksWithoutATransaction)),
        "ingest_group_is_atomic_under_a_mid_group_fault",
        "SY-30",
    );
}

#[test]
fn ingest_group_is_atomic_under_a_mid_group_fault_fails_a_store_that_commits_compensation_apart() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::CommitsCompensationApart)),
        "ingest_group_is_atomic_under_a_mid_group_fault",
        "SY-30",
    );
}

/// The mutant only the rule's demand for `Err` sees: its log is the faithful
/// store's, and its answer is a lie.
#[test]
fn ingest_group_is_atomic_under_a_mid_group_fault_fails_a_store_that_swallows_the_fault() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::SwallowsTheFault)),
        "ingest_group_is_atomic_under_a_mid_group_fault",
        "SY-30",
    );
}

/// The fixture's half: an armed fault that never fires lets the group land,
/// so the rule is not left comparing a log no ingest failed to write.
#[test]
fn ingest_group_is_atomic_under_a_mid_group_fault_fails_a_fixture_that_arms_nothing() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::ArmsNothing)),
        "ingest_group_is_atomic_under_a_mid_group_fault",
        "SY-30",
    );
}

#[test]
fn ingest_validates_every_event_not_the_head_fails_a_store_that_checks_only_each_groups_head() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::ChecksOnlyEachGroupsHead)),
        "ingest_validates_every_event_not_the_head",
        "SY-18",
    );
}

#[test]
fn ingest_validates_every_event_not_the_head_fails_a_store_that_leaves_compensation_unchecked() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::LeavesCompensationUnchecked)),
        "ingest_validates_every_event_not_the_head",
        "SY-18",
    );
}

/// The declaration off by one: only the rule's control, which writes events
/// exactly at each ceiling, can see it.
#[test]
fn ingest_validates_every_event_not_the_head_fails_a_store_that_refuses_at_the_limit() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::RefusesAtTheLimit)),
        "ingest_validates_every_event_not_the_head",
        "SY-18",
    );
}

/// The rule's arrangement A: two groups, each under the ceiling on its own.
#[test]
fn ingest_holds_the_call_to_its_tags_per_batch_ceiling_fails_a_store_that_counts_each_group_apart()
{
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::CountsEachGroupApart)),
        "ingest_holds_the_call_to_its_tags_per_batch_ceiling",
        "VT-36",
    );
}

/// The rule's arrangement B: the compensation alone takes the call over.
#[test]
fn ingest_holds_the_call_to_its_tags_per_batch_ceiling_fails_a_store_that_leaves_compensation_uncounted()
 {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::LeavesCompensationUncounted)),
        "ingest_holds_the_call_to_its_tags_per_batch_ceiling",
        "VT-36",
    );
}

/// The declaration off by one: only the rule's control sees it.
#[test]
fn ingest_holds_the_call_to_its_tags_per_batch_ceiling_fails_a_store_that_refuses_at_the_batch_limit()
 {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::RefusesAtTheBatchLimit)),
        "ingest_holds_the_call_to_its_tags_per_batch_ceiling",
        "VT-36",
    );
}

/// The refusal's limit, and with it its class: a call over the total is
/// `Split`, never `Park`.
#[test]
fn ingest_holds_the_call_to_its_tags_per_batch_ceiling_fails_a_store_that_refuses_the_total_as_per_event()
 {
    let all = outcomes(async || WrongFixture::new(Mistake::RefusesTheTotalAsPerEvent));
    fails_exactly(
        &all.iter()
            .map(|(name, outcome)| {
                let clause = outcome.as_ref().copied().map_err(Violation::clause);
                (*name, clause)
            })
            .collect::<Vec<_>>(),
        "ingest_holds_the_call_to_its_tags_per_batch_ceiling",
        "VT-36",
    );
    let message = all
        .iter()
        .find(|(name, _)| *name == "ingest_holds_the_call_to_its_tags_per_batch_ceiling")
        .and_then(|(_, outcome)| outcome.as_ref().err())
        .map(Violation::message);
    assert!(
        message.is_some_and(|message| message.contains("not as the tags per batch limit")),
        "{message:?}"
    );
}

/// SY-7's rule fails it, and one other rule notices without failing it:
/// SY-38's compensation-hidden half arranges a claim on the identity the
/// compensation should take, finds the compensation elsewhere, and says so as
/// a skip rather than a pass. Every other rule passes.
#[test]
fn only_the_adjudicator_compensates_fails_a_store_that_files_compensation_under_a_placeholder() {
    let all = verdicts(async || WrongFixture::new(Mistake::FilesCompensationUnderAPlaceholder));
    let (noticed, rest): (Vec<_>, Vec<_>) = all
        .into_iter()
        .partition(|(name, _)| *name == "an_unheld_own_identity_stops_the_ingest");
    let hidden_claim_unarranged = RuleOutcome::Skipped {
        capability: NO_HIDDEN_CLAIM,
        reason: NO_HIDDEN_CLAIM_REASON,
    };
    assert_eq!(
        noticed,
        [(
            "an_unheld_own_identity_stops_the_ingest",
            Ok(hidden_claim_unarranged)
        )]
    );
    fails_exactly(&rest, "only_the_adjudicator_compensates", "SY-7");
}

/// SY-10's rule fails it, and nothing else does. SY-7's rule sends no guard,
/// so the merge rule this store carries never fires there. The two stores in
/// SY-10's arrangement each take a claim under a guard their own log breaks,
/// and a spoke that judges it writes the reversal the hub alone was to write.
#[test]
fn directional_merge_rules_compose_fails_a_store_that_adjudicates_on_ingest() {
    let open = async || WrongFixture::new(Mistake::AdjudicatesOnIngest);
    fails_exactly(&verdicts(open), "directional_merge_rules_compose", "SY-10");
    // For the reason the clause names: the spoke judged what it pulled.
    let violation = block_on(ingest_rules::directional_merge_rules_compose(open))
        .expect_err("the rule rejects the store");
    assert!(
        violation
            .message()
            .starts_with("a claim pulled from the far end was counted as"),
        "the rule failed for another reason: {violation}"
    );
}

/// SY-10's rule fails it, by its own-claim check and nothing else: every log
/// holds the facts the walk expects by type and bytes, and the spoke's claim
/// is no longer held under the identity it was appended as. No other rule
/// appends a fact of its own and then ingests a peer's on the same type and
/// tags, so none sees the upsert.
#[test]
fn directional_merge_rules_compose_fails_a_store_that_remints_its_own_fact_when_contested() {
    let open = async || WrongFixture::new(Mistake::RemintsItsOwnFactWhenContested);
    fails_exactly(&verdicts(open), "directional_merge_rules_compose", "SY-10");
    let violation = block_on(ingest_rules::directional_merge_rules_compose(open))
        .expect_err("the rule rejects the store");
    assert!(
        violation
            .message()
            .contains("no longer holds its own claim"),
        "the rule failed for another reason: {violation}"
    );
}

/// A held event past the store's one chunk of identity lookups is written
/// again. Only a call longer than the chunk, holding a re-delivery behind it,
/// sees it, which is why SY-14's rule batches by VT-24's floor.
#[test]
fn bulk_ingest_is_idempotent_in_bounded_round_trips_fails_a_store_that_looks_up_one_chunk_of_identities()
 {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::LooksUpOneChunkOfIdentities)),
        "bulk_ingest_is_idempotent_in_bounded_round_trips",
        "SY-14",
    );
}

/// A store whose ingest refuses a call of 65 events refuses the minimum
/// peer's 128-event push, and the rule reports that refusal under VT-24, the
/// floor it breaks, rather than SY-14.
///
/// Its fixture states the cap it enforces, [`StatesItsCap`], so the mistake
/// is the floor alone: VT-24's batch-length rule holds the store to the 64 it
/// declares and passes it, which is that rule leaving the floor to this one.
#[test]
fn bulk_ingest_is_idempotent_in_bounded_round_trips_fails_a_store_that_caps_the_call_below_the_floor()
 {
    fails_exactly(
        &verdicts(async || StatesItsCap(WrongFixture::new(Mistake::CapsTheCallBelowTheFloor))),
        "bulk_ingest_is_idempotent_in_bounded_round_trips",
        "VT-24",
    );
}

/// A [`WrongFixture`] that declares [`CALL_CAP_BELOW_THE_FLOOR`] as its
/// events-per-call ceiling, and delegates the rest.
struct StatesItsCap(WrongFixture);

impl IngestFixture for StatesItsCap {
    type Store = WrongHandle;

    const MID_GROUP_FAULT: Capability = WrongFixture::MID_GROUP_FAULT;
    const MAX_EVENT_DATA_LEN: Option<usize> = WrongFixture::MAX_EVENT_DATA_LEN;
    const MAX_TAGS_PER_EVENT: Option<usize> = WrongFixture::MAX_TAGS_PER_EVENT;
    const MAX_METADATA_LEN: Option<usize> = WrongFixture::MAX_METADATA_LEN;
    const MAX_TAGS_PER_BATCH: Option<usize> = WrongFixture::MAX_TAGS_PER_BATCH;
    /// The cap [`Mistake::CapsTheCallBelowTheFloor`] enforces, and under it
    /// the faithful store's own, which is wider.
    const MAX_EVENTS_PER_BATCH: Option<usize> = Some(CALL_CAP_BELOW_THE_FLOOR);
    const REMOVAL: Capability = WrongFixture::REMOVAL;

    async fn connect(&self) -> Self::Store {
        self.0.connect().await
    }

    async fn remove_outside_port(&self, positions: &[SequencePosition]) -> Removed {
        self.0.remove_outside_port(positions).await
    }

    async fn arm_mid_group_fault(&self, after: usize) -> Result<(), Violation> {
        self.0.arm_mid_group_fault(after).await
    }
}

#[test]
fn ingest_holds_the_call_to_its_events_per_batch_ceiling_fails_a_store_that_counts_each_group_apart()
 {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::CountsEachGroupsLengthApart)),
        "ingest_holds_the_call_to_its_events_per_batch_ceiling",
        "VT-24",
    );
}

#[test]
fn ingest_holds_the_call_to_its_events_per_batch_ceiling_fails_a_store_that_leaves_compensation_out()
 {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::LeavesCompensationOutOfTheLength)),
        "ingest_holds_the_call_to_its_events_per_batch_ceiling",
        "VT-24",
    );
}

/// Only the control sees it: every over call is refused either way.
#[test]
fn ingest_holds_the_call_to_its_events_per_batch_ceiling_fails_a_store_that_refuses_at_the_limit() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::RefusesAtTheLengthLimit)),
        "ingest_holds_the_call_to_its_events_per_batch_ceiling",
        "VT-24",
    );
}

/// The refusal is the right one; only the log read back after it shows the
/// call was written.
#[test]
fn ingest_holds_the_call_to_its_events_per_batch_ceiling_fails_a_store_that_refuses_after_writing()
{
    let open = async || WrongFixture::new(Mistake::RefusesTheLengthAfterWriting);
    fails_exactly(
        &verdicts(open),
        "ingest_holds_the_call_to_its_events_per_batch_ceiling",
        "VT-24",
    );
    let violation =
        block_on(ingest_rules::ingest_holds_the_call_to_its_events_per_batch_ceiling(open))
            .expect_err("the rule rejects the store");
    assert!(
        violation.message().contains("changed the store"),
        "the rule failed for another reason: {violation}"
    );
}

#[test]
fn a_removed_event_is_not_readmitted_fails_a_store_that_resurrects_a_removed_foreign_event() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::Resurrects)),
        "a_removed_event_is_not_readmitted",
        "SY-40",
    );
}

#[test]
fn a_removed_event_is_not_readmitted_fails_a_store_that_refuses_a_removed_own_identity() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::RefusesARemovedOwnIdentity)),
        "a_removed_event_is_not_readmitted",
        "SY-40",
    );
}

#[test]
fn a_removed_event_is_not_readmitted_fails_a_store_that_skips_every_unheld_own_identity() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::SkipsEveryUnheldOwnIdentity)),
        "a_removed_event_is_not_readmitted",
        "SY-40",
    );
}

/// The handle held across the removal skips; only the one connected after it
/// shows the record was never the store's. The message names that half.
#[test]
fn a_removed_event_is_not_readmitted_fails_a_store_that_records_removals_per_handle() {
    let all = outcomes(async || WrongFixture::new(Mistake::RecordsRemovalsPerHandle));
    let verdicts: Vec<_> = all
        .iter()
        .map(|(name, outcome)| (*name, outcome.as_ref().copied().map_err(Violation::clause)))
        .collect();
    fails_exactly(&verdicts, "a_removed_event_is_not_readmitted", "SY-40");
    let (_, outcome) = all
        .iter()
        .find(|(name, _)| *name == "a_removed_event_is_not_readmitted")
        .expect("the rule is in the enumeration");
    let violation = outcome.as_ref().expect_err("the rule fails the mutant");
    assert!(
        violation
            .message()
            .contains("through a handle connected after the removal"),
        "{violation}"
    );
}

#[test]
fn a_removed_event_is_not_readmitted_fails_a_store_that_compensates_a_removed_group() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::CompensatesARemovedGroup)),
        "a_removed_event_is_not_readmitted",
        "SY-40",
    );
}

/// A fixture that grants removal and forgets to override it is refused by
/// the rule, which asserts on the fixture's answer first.
#[test]
fn a_removed_event_is_not_readmitted_fails_a_fixture_that_removes_nothing() {
    let outcome = block_on(ingest_rules::a_removed_event_is_not_readmitted(
        async || ForgetsToRemove(WrongFixture::new(Mistake::Faithful)),
    ));

    let violation = outcome.expect_err("a removal that removed nothing proves nothing");
    assert_eq!(violation.clause(), "SY-40");
    assert!(violation.message().contains("Nothing"), "{violation}");
}

/// The faithful store, granting removal and keeping the provided
/// `remove_outside_port`.
struct ForgetsToRemove(WrongFixture);

impl IngestFixture for ForgetsToRemove {
    type Store = WrongHandle;
    const REMOVAL: Capability = Capability::SUPPORTED;

    async fn connect(&self) -> Self::Store {
        self.0.connect().await
    }
}

/// The rule SY-42's mistakes are each written against, and no other.
fn fails_only_the_reuse_rule(mistake: Mistake) {
    fails_exactly(
        &verdicts(async || WrongFixture::new(mistake)),
        "a_reused_identity_is_skipped_and_reported",
        "SY-42",
    );
}

#[test]
fn a_reused_identity_is_skipped_and_reported_fails_a_store_that_skips_in_silence() {
    fails_only_the_reuse_rule(Mistake::SkipsInSilence);
}

#[test]
fn a_reused_identity_is_skipped_and_reported_fails_a_store_that_refuses_the_call() {
    fails_only_the_reuse_rule(Mistake::RefusesAReusedIdentity);
}

#[test]
fn a_reused_identity_is_skipped_and_reported_fails_a_store_that_reports_only_the_first() {
    fails_only_the_reuse_rule(Mistake::ReportsOnlyTheFirstReuse);
}

#[test]
fn a_reused_identity_is_skipped_and_reported_fails_a_store_that_compares_a_rounded_time() {
    fails_only_the_reuse_rule(Mistake::ComparesARoundedTime);
}

#[test]
fn a_reused_identity_is_skipped_and_reported_fails_a_store_that_compares_only_the_payload() {
    fails_only_the_reuse_rule(Mistake::ComparesOnlyThePayload);
}

#[test]
fn a_reused_identity_is_skipped_and_reported_fails_a_store_that_misses_a_clash_in_the_call() {
    fails_only_the_reuse_rule(Mistake::ComparesOnlyWithTheSnapshot);
}

#[test]
fn a_reused_identity_is_skipped_and_reported_fails_a_store_that_overwrites_the_held_event() {
    fails_only_the_reuse_rule(Mistake::OverwritesTheHeldEvent);
}

#[test]
fn a_removed_event_is_not_readmitted_fails_a_store_that_reports_a_removed_identity() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::ReportsARemovedIdentity)),
        "a_removed_event_is_not_readmitted",
        "SY-42",
    );
}

#[test]
fn a_guard_holds_against_a_concurrent_ingest_fails_a_store_whose_guard_sees_only_appends() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::GuardsWithoutSeeingIngests)),
        "a_guard_holds_against_a_concurrent_ingest",
        "ES-25",
    );
}

#[test]
fn the_losing_event_is_never_read_unresolved_fails_a_store_that_compensates_after_commit() {
    fails_exactly(
        &verdicts(async || WrongFixture::new(Mistake::CompensatesAfterCommit)),
        "the_losing_event_is_never_read_unresolved",
        "SY-2",
    );
}
