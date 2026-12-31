//! The ingest rules, their one enumeration, and the two emitters.
//!
//! Private: what a caller reaches is [`ingest_rules`], re-exported at the
//! crate root, and the macros, which `#[macro_export]` puts there regardless.

/// The `capability` SY-38's rule reports when the store did not put the
/// rule's compensation where its arrangement needed it.
///
/// Not a fixture constant, which is why it is a description rather than an
/// identifier: SY-37's [`NO_SECOND_PAGE`](crate::NO_SECOND_PAGE) is the
/// precedent. Gaps are legal, so a store may place a compensation anywhere
/// above the head.
pub const NO_HIDDEN_CLAIM: &str = "the position an ingest's compensation takes";

/// The reason SY-38's rule reports when it could not arrange a claim hidden
/// by the call's own compensation.
///
/// Written by this crate rather than by the fixture, because it is the same
/// sentence for every store that earns it.
pub const NO_HIDDEN_CLAIM_REASON: &str = "this store did not put the rule's compensation on the identity the rule \
     claimed, two positions past the head it assigned, so a claim the call's own compensation would \
     hide was never arranged; SY-38's unheld-claim half held, and its compensation-hidden half is \
     unverified for this store";

/// The `capability` SY-18's ingest rule reports when the fixture declares no
/// per-event ceiling it can exercise.
///
/// Names all three [`IngestFixture`](crate::IngestFixture) constants, because
/// the rule needs every one of them absent, or too large to allocate, before
/// it has nothing to do: `happenstance_testkit::NO_STORE_LIMITS` is the
/// precedent.
pub const NO_PER_EVENT_LIMITS: &str = "MAX_EVENT_DATA_LEN, MAX_TAGS_PER_EVENT, MAX_METADATA_LEN";

/// The reason SY-18's ingest rule reports when it exercised no ceiling.
///
/// Written by this crate rather than by the fixture, because it is the same
/// sentence for every store that earns it.
pub const NO_PER_EVENT_LIMITS_REASON: &str = "this fixture declares no per-event ceiling the rule can exercise, none \
     at all or only ones at or above the sizes this crate will allocate, so a \
     store that checks only the head of each group could not be told from one \
     that checks every event; the rule is unverified for this store";

/// The most tags SY-18's ingest rule puts on one event, whatever ceiling the
/// fixture declares (H-13).
///
/// A declared `MAX_TAGS_PER_EVENT` at or above this is not exercised: the
/// over-ceiling event carries one tag more than the ceiling, and the rule does
/// not allocate a number it was handed. Byte ceilings are capped by
/// [`MAX_PROVOKED_BATCH_BYTES`](crate::MAX_PROVOKED_BATCH_BYTES) for the same
/// reason.
pub const MAX_PROVOKED_TAGS: usize = 4_096;

/// The `capability` VT-36's ingest rule reports when the fixture declares no
/// tags-per-batch ceiling it can exercise: the
/// [`IngestFixture`](crate::IngestFixture) constant it reads.
pub const NO_TAGS_PER_BATCH_LIMIT: &str = "MAX_TAGS_PER_BATCH";

/// The reason VT-36's ingest rule reports when it exercised no ceiling.
///
/// Written by this crate rather than by the fixture, because it is the same
/// sentence for every store that earns it.
pub const NO_TAGS_PER_BATCH_LIMIT_REASON: &str = "this fixture declares no tags-per-batch ceiling the \
     rule can exercise, none at all or one at or above the total this crate will allocate, so a \
     store that counts each group, or only the foreign events, could not be told from one that \
     counts the whole call; the rule is unverified for this store";

/// The most tags VT-36's ingest rule puts in one call, whatever ceiling the
/// fixture declares (H-13).
///
/// A declared `MAX_TAGS_PER_BATCH` at or above this is not exercised: the
/// over-ceiling call carries one tag more than the ceiling, and the rule does
/// not allocate a number it was handed. Twice the one ceiling a shipped
/// adapter declares, `happenstance-cloudflare`'s 262,144, so that one is
/// exercised; one call at this cap is about half a million owned tags.
pub const MAX_PROVOKED_TAGS_PER_BATCH: usize = 524_288;

/// The reason VT-36's ingest rule reports, under [`NO_TAGS_PER_BATCH_LIMIT`],
/// when the fixture's tags-per-batch ceiling is reachable under its
/// events-per-call ceiling and the rule's own calls are not.
///
/// The rule spreads tags one under a declared per-event ceiling and adds two
/// compensation events, so its over-ceiling call can be a few events longer
/// than the shortest one that crosses the ceiling. A store declared that close
/// to its two other ceilings is coherent, and is not failed for the rule's
/// margin.
pub const TAGS_PER_BATCH_PAST_THE_CALL_LENGTH_REASON: &str = "this fixture's tags-per-batch \
     ceiling is reachable under its events-per-call ceiling, but the rule's calls, one tag under \
     the per-event ceiling to an event and two compensation events, would be refused as too long \
     first, so the store's tags-per-batch refusal could not be told from its length refusal; the \
     rule is unverified for this store";

/// The `capability` VT-24's ingest rule reports when the fixture declares no
/// events-per-call ceiling it can exercise: the
/// [`IngestFixture`](crate::IngestFixture) constant it reads.
pub const NO_EVENTS_PER_BATCH_LIMIT: &str = "MAX_EVENTS_PER_BATCH";

/// The reason VT-24's ingest rule reports when it exercised no ceiling.
///
/// Written by this crate rather than by the fixture, because it is the same
/// sentence for every store that earns it.
pub const NO_EVENTS_PER_BATCH_LIMIT_REASON: &str = "this fixture declares no events-per-call \
     ceiling the rule can exercise, none at all or one at or above the length this crate will \
     allocate, so a store that counts each group, or only the foreign events, could not be told \
     from one that counts the whole call; the rule is unverified for this store";

/// The ingest rules. See the [crate documentation](crate) for what each covers.
///
/// Each rule is an async function taking `impl AsyncFn() -> F`, how to make a
/// fixture rather than a fixture, as in the event-store family, and returning
/// `Result<RuleOutcome, Violation>`.
///
/// # What no rule here does
///
/// **Decode a payload** (SY-35). Events are compared whole, identity, recorded
/// time and the opaque bytes, and never parsed.
///
/// **Assert a local position it did not read back.** The specification permits
/// gaps, so every local position compared is one the store assigned. The
/// literal positions below are **origin** positions: facts a peer supplies.
///
/// **Locate an event by identity, except VT-5's.** The other rules find what
/// they wrote by its distinct opaque bytes, so a store that re-mints on ingest
/// fails VT-5's rule and only that one.
///
/// **Assume an identity the store did not state.** Each rule awaits the
/// store's [`store_id`](happenstance_sync::IngestStore::store_id) before it
/// arranges anything, and a failed read is a violation of the rule's own
/// clause rather than a reason to carry on.
pub mod ingest_rules {
    use alloc::format;
    use alloc::string::String;
    use alloc::vec::Vec;

    use alloc::vec;

    use happenstance_core::{
        Event, EventId, EventStore, EventType, Query, ReadOptions, RecordedAt, SequencePosition,
        SequencedEvent, StoreId, StoreLimit, Tag, Tags, collect,
    };
    use happenstance_sync::{
        Classify, FailureClass, IngestError, IngestGroup, IngestStore, Ingested, ReplicatedEvent,
        Watermark,
    };
    use happenstance_testkit::RuleOutcome;

    use super::{
        MAX_PROVOKED_TAGS, MAX_PROVOKED_TAGS_PER_BATCH, NO_EVENTS_PER_BATCH_LIMIT,
        NO_EVENTS_PER_BATCH_LIMIT_REASON, NO_HIDDEN_CLAIM, NO_HIDDEN_CLAIM_REASON,
        NO_PER_EVENT_LIMITS, NO_PER_EVENT_LIMITS_REASON, NO_TAGS_PER_BATCH_LIMIT,
        NO_TAGS_PER_BATCH_LIMIT_REASON, TAGS_PER_BATCH_PAST_THE_CALL_LENGTH_REASON,
    };

    use crate::violation::{Violation, ensure};
    use crate::{IngestFixture, MAX_PROVOKED_BATCH_BYTES, MAX_PROVOKED_BATCH_EVENTS};

    // VT-36's arrangements, a file of their own because this one is long
    // enough. A child module, so it reaches the helpers below through `super`
    // without widening any of them.
    mod batch_scope;
    // VT-24's, the same three calls counted in events rather than tags.
    mod batch_length;
    // SY-7's arrangement and the runner the rule plays, beside VT-36's for the
    // same reason.
    mod adjudication;
    // SY-10's two topologies and the per-direction runner the rule plays.
    mod topology;
    // The seat family's merge rule, through the shipped hook both mount.
    mod seat_rule;
    // SY-14's call at VT-24's floor, and the first delivery scattered over it.
    mod bulk;
    // SY-40's removed events, foreign and own, offered again.
    mod removal;
    // SY-42's reused identities, one differing field at a time.
    mod divergence;
    // SY-2's conflict, adjudicated, and the reader watching it land.
    mod resolution;
    // SY-19's two stores, and one set of events in two arrival orders.
    mod disagreement;
    // ES-25's guarded append, racing the ingest its guard forbids.
    mod guarded_append;

    const SHIPPED: EventType = EventType::from_static("Shipped");
    const LOCAL: EventType = EventType::from_static("Local");
    const COMPENSATED: EventType = EventType::from_static("Compensated");

    /// VT-5's origin.
    const IDENTITY_ORIGIN: StoreId = StoreId::from_bytes([0x71; 16]);
    /// VT-9's origin.
    const RECORDED_ORIGIN: StoreId = StoreId::from_bytes([0x76; 16]);
    /// SY-5's origin.
    const TAIL_ORIGIN: StoreId = StoreId::from_bytes([0x72; 16]);
    /// SY-12's two origins, which record one byte-identical fact each.
    const DEDUPE_ORIGIN: StoreId = StoreId::from_bytes([0x73; 16]);
    const TWIN_ORIGIN: StoreId = StoreId::from_bytes([0x74; 16]);

    /// Bytes that are not UTF-8 and parse as no codec: two bytes UTF-8 never
    /// uses, a NUL and a two-byte sequence cut off by a non-continuation byte. A store that had to
    /// decode a payload to dedupe it fails on these (SY-35).
    const UNDECODABLE: &[u8; 5] = b"\xFF\xFE\x00\xC3\x28";

    /// SY-38's origin, for the foreign events around each claim.
    const CLAIM_ORIGIN: StoreId = StoreId::from_bytes([0x75; 16]);

    /// SY-30's origin, for the group a fault is armed inside.
    const ATOMIC_ORIGIN: StoreId = StoreId::from_bytes([0x77; 16]);

    /// SY-18's origin, for the events held to the declared ceilings.
    const CEILING_ORIGIN: StoreId = StoreId::from_bytes([0x78; 16]);

    /// VT-5: an ingested event keeps the [`EventId`] its origin minted.
    ///
    /// One group of two foreign events, at origin positions 4 and 9. Read
    /// back, exactly one held event carries each identity, with the bytes
    /// that were sent; the store answers `contains_event_id` for both, and its
    /// watermark for the origin is the higher of the two origin positions.
    /// The recorded time is not compared here: it is VT-9's, and
    /// [`ingest_preserves_the_recorded_time`] owns it, so a store that
    /// restamps fails that rule and not this one.
    ///
    /// # Rejects
    ///
    /// A store that re-mints an ingested event under its own identity, keeping
    /// the origin's only for its own bookkeeping.
    /// `tests/wrong_ingest_stores.rs` carries it.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of VT-5 if the store refuses the ingest, miscounts it,
    /// or holds anything but the sent identity and bytes.
    pub async fn ingest_preserves_origin_identity<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "VT-5";
        let fixture = open().await;
        let store = fixture.connect().await;
        ensure_foreign(&store, &[IDENTITY_ORIGIN], CLAUSE).await?;
        let sent = [
            shipped(IDENTITY_ORIGIN, 4, -86_400_000, b"vt5-before-1970", CLAUSE)?,
            shipped(IDENTITY_ORIGIN, 9, 1_700_000_000_000, b"vt5-after", CLAUSE)?,
        ];

        let ingested = ingest(&store, &[IngestGroup::new(&sent, &[])], CLAUSE).await?;

        ensure(ingested.appended == 2, CLAUSE, || {
            format!("the store reported {ingested:?} for two events it did not hold")
        })?;
        let log = read_all(&store, CLAUSE).await?;
        for event in &sent {
            let carrying: Vec<&SequencedEvent> =
                log.iter().filter(|row| row.id == event.id).collect();
            let [landed] = carrying.as_slice() else {
                return Err(Violation::new(
                    CLAUSE,
                    format!(
                        "{} held events carry {}, which was sent once; an ingested event \
                         keeps the identity its origin minted",
                        carrying.len(),
                        event.id
                    ),
                ));
            };
            ensure(landed.event == event.event, CLAUSE, || {
                format!("{} is held with bytes other than the ones sent", event.id)
            })?;
            ensure(holds(&store, event.id, CLAUSE).await?, CLAUSE, || {
                format!(
                    "the store holds {} and contains_event_id denies it",
                    event.id
                )
            })?;
        }
        let watermark = watermark(&store, CLAUSE).await?;
        let highest = sent.iter().map(|event| event.id.position()).max();
        ensure(watermark.get(IDENTITY_ORIGIN) == highest, CLAUSE, || {
            format!(
                "the watermark for {IDENTITY_ORIGIN} is {:?}; the highest origin position \
                 sent was {highest:?}",
                watermark.get(IDENTITY_ORIGIN)
            )
        })?;
        Ok(RuleOutcome::Ran)
    }

    /// VT-9: an ingested event keeps the [`RecordedAt`] its origin carried,
    /// unchanged; a store stamps only what it accepts from a local append.
    ///
    /// One local event first, stamped by the store with whatever its clock
    /// reads. Then one call of two groups from one origin: three events at
    /// origin positions 2, 3 and 5, recorded before 1970, off a whole second,
    /// and earlier than the event the origin numbered before it; and two at
    /// positions 8 and 9, the second recorded in 2200, later than any store's
    /// clock will read. Read back, each sent event is held with the recorded time
    /// it was sent with. Events are found by their distinct bytes, never by
    /// identity, so a store that re-mints fails VT-5's rule and not this one.
    ///
    /// Each held time is compared with the one its origin sent and with
    /// nothing else: never with another held time, with a position, or with
    /// the harness's clock, which VT-9 and CF-33 both forbid.
    ///
    /// # Rejects
    ///
    /// A store that restamps an ingested event with its arrival time, the one
    /// VT-9's `Rejects:` names; one that keeps whole seconds; one that keeps
    /// the time unsigned and holds a time before 1970 as the epoch; one that
    /// holds recorded times non-decreasing with position; one that binds
    /// one time per group, its head's; and one that clamps a time from the
    /// future to its own clock. `tests/wrong_ingest_stores.rs` carries all
    /// six.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of VT-9 if the store refuses a write, miscounts the
    /// ingest, holds a sent event other than once, or holds one with a
    /// recorded time other than the one sent.
    pub async fn ingest_preserves_the_recorded_time<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "VT-9";
        let fixture = open().await;
        let store = fixture.connect().await;
        ensure_foreign(&store, &[RECORDED_ORIGIN], CLAUSE).await?;
        append(&store, &[opaque(LOCAL, b"vt9-local", CLAUSE)?], CLAUSE).await?;
        let first = [
            shipped(RECORDED_ORIGIN, 2, -1_234, b"vt9-before-1970", CLAUSE)?,
            shipped(
                RECORDED_ORIGIN,
                3,
                1_700_000_000_123,
                b"vt9-off-a-second",
                CLAUSE,
            )?,
            shipped(
                RECORDED_ORIGIN,
                5,
                1_600_000_000_456,
                b"vt9-earlier",
                CLAUSE,
            )?,
        ];
        let second = [
            shipped(
                RECORDED_ORIGIN,
                8,
                1_650_000_000_789,
                b"vt9-second-group",
                CLAUSE,
            )?,
            // 2200-01-01, inside the ±2^53 a JavaScript number carries exactly.
            shipped(
                RECORDED_ORIGIN,
                9,
                7_258_118_400_123,
                b"vt9-far-future",
                CLAUSE,
            )?,
        ];
        let groups = [
            IngestGroup::new(&first, &[]),
            IngestGroup::new(&second, &[]),
        ];

        let ingested = ingest(&store, &groups, CLAUSE).await?;

        ensure_counts(ingested, (5, 0, 0), "five new foreign events", CLAUSE)?;
        let log = read_all(&store, CLAUSE).await?;
        for sent in first.iter().chain(&second) {
            let held = held_once(&log, &sent.event, CLAUSE)?;
            ensure(held.recorded_at == sent.recorded_at, CLAUSE, || {
                format!(
                    "{} was recorded at {} by its origin and is held as recorded at {}; an \
                     ingested event keeps the time its origin recorded",
                    sent.id, sent.recorded_at, held.recorded_at
                )
            })?;
        }
        Ok(RuleOutcome::Ran)
    }

    /// SY-5: an ingested event, and its compensation, land at the tail, above
    /// every position assigned before the call, and the log below the old
    /// head is unchanged.
    ///
    /// Three local events are appended. One group then arrives from an origin
    /// that numbered its events 1 and 2, below the local head, which is what
    /// tempts a merge, with one compensation event. Read back, every event at
    /// or below the old head is what was there before, whole, and each foreign
    /// event and the compensation is held once, above it. Events are found by
    /// their distinct bytes, never by identity.
    ///
    /// # Rejects
    ///
    /// An order-preserving merge: a store that inserts an ingested event where
    /// its origin numbered it and renumbers what follows, so a projection that
    /// had read past that position never sees it.
    /// `tests/wrong_ingest_stores.rs` carries it.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-5 if the store refuses a write, rewrites the log
    /// below the old head, or holds a written event other than once above it.
    pub async fn ingested_events_land_above_the_local_head<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "SY-5";
        let fixture = open().await;
        let store = fixture.connect().await;
        ensure_foreign(&store, &[TAIL_ORIGIN], CLAUSE).await?;
        let local = [
            opaque(LOCAL, b"sy5-local-1", CLAUSE)?,
            opaque(LOCAL, b"sy5-local-2", CLAUSE)?,
            opaque(LOCAL, b"sy5-local-3", CLAUSE)?,
        ];
        let head_before = append(&store, &local, CLAUSE).await?;
        let prefix = read_all(&store, CLAUSE).await?;
        let sent = [
            shipped(TAIL_ORIGIN, 1, 1_800_000_000_000, b"sy5-foreign-1", CLAUSE)?,
            shipped(TAIL_ORIGIN, 2, 1_800_000_000_001, b"sy5-foreign-2", CLAUSE)?,
        ];
        let answer = [opaque(COMPENSATED, b"sy5-compensation", CLAUSE)?];

        ingest(&store, &[IngestGroup::new(&sent, &answer)], CLAUSE).await?;

        let log = read_all(&store, CLAUSE).await?;
        let below: Vec<&SequencedEvent> = log
            .iter()
            .filter(|row| row.position <= head_before)
            .collect();
        ensure(below.iter().copied().eq(&prefix), CLAUSE, || {
            format!(
                "the log at or below the old head {head_before} changed across an ingest: it \
                 held {} events there and now holds {}, or holds them differently",
                prefix.len(),
                below.len()
            )
        })?;
        for written in sent.iter().map(|event| &event.event).chain(&answer) {
            let landed = held_once(&log, written, CLAUSE)?;
            ensure(landed.position > head_before, CLAUSE, || {
                format!(
                    "an ingested event of type {} landed at {}, at or below the head {head_before} \
                     the store had assigned before the call",
                    written.event_type(),
                    landed.position
                )
            })?;
        }
        Ok(RuleOutcome::Ran)
    }

    /// SY-19: two stores that ingest the same events in opposite orders each
    /// keep their own arrival order, and each one's append conditions are
    /// judged by it.
    ///
    /// Two origins send two events each. One numbers its from 1, the other
    /// above a billion, so no arrival order matches the origins' numbers at
    /// both stores. The first store takes one origin's pair and then the
    /// other's; the second store takes them the other way round. At each
    /// store the events sit in the order they arrived, a local append whose
    /// condition had read everything before the second pair is refused, and
    /// one whose condition had read to the head is accepted.
    ///
    /// That the two orders differ is allowed, and is what the rule arranges.
    /// It asserts that each store's own contract survives it.
    ///
    /// # Rejects
    ///
    /// A store that compares a condition's `after` with the position an
    /// event's origin gave it, because `id` is the column it indexed. Every
    /// event it wrote itself carries the same number in both places, so only
    /// an ingested one shows it: a current decision is refused for ever, or a
    /// stale one is accepted. `tests/wrong_ingest_stores.rs` carries it. The
    /// order-preserving merge SY-5 rejects fails here as well.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-19 if the fixture gives both stores one identity,
    /// or if a store refuses an ingest, holds the events in another order than
    /// they arrived, accepts the stale append or refuses the current one.
    pub async fn two_peers_disagree_on_total_order<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        let (one, other) = (open().await, open().await);
        let (one, other) = (one.connect().await, other.connect().await);
        for store in [&one, &other] {
            disagreement::ensure_strangers(store).await?;
        }
        disagreement::ensure_apart(&one, &other).await?;

        let sent = disagreement::Sent::new()?;
        disagreement::judge(&one, sent.high_then_low()).await?;
        disagreement::judge(&other, sent.low_then_high()).await?;
        Ok(RuleOutcome::Ran)
    }

    /// SY-12: a re-delivery is decided on the event's identity alone, which
    /// the store reaches without decoding a byte of the payload. With SY-11's
    /// store half: a group that was wholly a re-delivery writes no
    /// compensation.
    ///
    /// Every payload and metadata here is bytes that are not UTF-8 and parse
    /// as no codec. One group carries two events from one origin and a third
    /// from a second origin whose type, tags, data, metadata and recorded time
    /// are byte-identical to the first's, so only the identity tells them
    /// apart, and one compensation event. The first delivery lands all three
    /// and the compensation; the same batch again lands nothing, writes no
    /// compensation and leaves the log and head as they were; and a batch of
    /// one held event and one new one lands exactly the new one.
    ///
    /// # Rejects
    ///
    /// A store that dedupes on content, which drops the second origin's
    /// identical fact as though it were the first again; one that decodes a
    /// payload to reach its dedupe key, and skips bytes it cannot parse; and
    /// one that writes a group's compensation again when the group was a
    /// re-delivery. `tests/wrong_ingest_stores.rs` carries all three. SY-3's `Rule:` line
    /// names this rule since ADR-0108: its redelivery half is SY-3's assertion.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-12 if the store refuses an ingest, miscounts one,
    /// or holds other than what the three deliveries should leave.
    pub async fn dedupe_reaches_identity_without_decoding<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "SY-12";
        let fixture = open().await;
        let store = fixture.connect().await;
        ensure_foreign(&store, &[DEDUPE_ORIGIN, TWIN_ORIGIN], CLAUSE).await?;
        let first = undecodable(DEDUPE_ORIGIN, 1, b'1', CLAUSE)?;
        let second = undecodable(DEDUPE_ORIGIN, 2, b'2', CLAUSE)?;
        // The twin shares every byte with `first`, recorded time included:
        // the duplication is the arrangement.
        let twin = ReplicatedEvent::new(
            EventId::new(TWIN_ORIGIN, first.id.position()),
            first.recorded_at,
            first.event.clone(),
        );
        let answer = [opaque(COMPENSATED, &undecodable_bytes(b'c'), CLAUSE)?];
        let batch = [first, second.clone(), twin];
        let group = [IngestGroup::new(&batch, &answer)];

        let delivered = ingest(&store, &group, CLAUSE).await?;
        ensure_counts(delivered, (3, 0, 1), "the first delivery", CLAUSE)?;
        let log = read_all(&store, CLAUSE).await?;
        let twins = log.iter().filter(|row| row.event == batch[0].event).count();
        ensure(twins == 2, CLAUSE, || {
            format!(
                "two origins each sent one byte-identical event and the store holds {twins}; \
                 only their identities differ, and both are new"
            )
        })?;
        held_once(&log, &answer[0], CLAUSE)?;
        let head_before = head(&store, CLAUSE).await?;

        let again = ingest(&store, &group, CLAUSE).await?;
        ensure_counts(again, (0, 3, 0), "the same batch again", CLAUSE)?;
        ensure(read_all(&store, CLAUSE).await? == log, CLAUSE, || {
            String::from("a re-delivery of a held batch changed the log")
        })?;
        let head_after = head(&store, CLAUSE).await?;
        ensure(head_after == head_before, CLAUSE, || {
            format!("a re-delivery moved the head from {head_before:?} to {head_after:?}")
        })?;

        let third = undecodable(DEDUPE_ORIGIN, 3, b'3', CLAUSE)?;
        let partial = [second, third];
        let landed = ingest(&store, &[IngestGroup::new(&partial, &[])], CLAUSE).await?;
        ensure_counts(landed, (1, 1, 0), "one held event and one new one", CLAUSE)?;
        let grown = read_all(&store, CLAUSE).await?;
        held_once(&grown, &partial[1].event, CLAUSE)?;
        // Identity, time and bytes, and not position: where the new event
        // lands, and whether anything moved for it, is SY-5's to judge.
        let rest: Vec<&SequencedEvent> = grown
            .iter()
            .filter(|row| row.event != partial[1].event)
            .collect();
        let kept = |before: &SequencedEvent| {
            rest.iter().any(|after| {
                after.id == before.id
                    && after.recorded_at == before.recorded_at
                    && after.event == before.event
            })
        };
        ensure(
            rest.len() == log.len() && log.iter().all(kept),
            CLAUSE,
            || {
                format!(
                    "a batch of one held event and one new one changed the log by more than the \
                 new event: {} other events were held before and {} are now",
                    log.len(),
                    rest.len()
                )
            },
        )?;
        Ok(RuleOutcome::Ran)
    }

    /// SY-38: an event claiming the store's own identity at a position the
    /// store did not hold when the call began refuses the **whole** call as
    /// [`IngestError::UnheldOwnIdentity`], class [`FailureClass::Stop`], and
    /// writes nothing. A held own identity is a re-delivery, and a skip.
    ///
    /// Three arrangements, each on a fresh fixture, and every claimed position
    /// computed from the head the store assigned:
    ///
    /// 1. **The unheld claim.** After one local event, two groups arrive, and
    ///    the claim, three positions past the head, is the second event of the
    ///    second. The call is refused naming the claim; the log, head and
    ///    watermark are as they were; and the store holds none of the three.
    /// 2. **The held echo.** The store's own local event, sent back to it, is
    ///    skipped, and nothing changes.
    /// 3. **The claim the call's own compensation would hide.** The first group
    ///    carries a compensation, which a dense store mints two positions past
    ///    the head; the second group claims exactly that identity. The call is
    ///    refused naming it, and writes nothing. The rule then ingests the
    ///    first group alone to see where its compensation lands. A store that
    ///    leaves a gap there was never shown the hidden claim, which the
    ///    specification permits, so the rule reports
    ///    [`Skipped`](RuleOutcome::Skipped) with [`NO_HIDDEN_CLAIM`] rather
    ///    than a pass.
    ///
    /// This refusal is the one SY-33's rule, when it is written, must exempt
    /// (ADR-0098): it is about the store's own identity, never about an
    /// event's content.
    ///
    /// # Rejects
    ///
    /// A store that drops the claim as a re-delivery and writes the rest; one
    /// that checks only the batch's first event; one that commits group by
    /// group and keeps the groups before the claim; one that refuses a claim
    /// only when it lands, so a claim meeting the call's own compensation is
    /// skipped and two events share one identity; and one that refuses a held
    /// echo too. `tests/wrong_ingest_stores.rs` carries all five, and the
    /// conformant store that leaves a gap, which this rule must skip.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-38 if any arrangement's ingest is accepted, or
    /// refused other than as the unheld claim it carries, or writes anything,
    /// or if the echo is not a skip.
    pub async fn an_unheld_own_identity_stops_the_ingest<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        an_unheld_claim_is_refused(&open().await).await?;
        a_held_echo_is_a_skip(&open().await).await?;
        a_claim_the_compensation_would_hide(&open().await).await
    }

    /// SY-38, the clause every arrangement below reports under.
    const SY_38: &str = "SY-38";

    /// SY-38's first arrangement: the unheld claim.
    async fn an_unheld_claim_is_refused<F: IngestFixture>(fixture: &F) -> Result<(), Violation> {
        let store = fixture.connect().await;
        let own = ensure_foreign(&store, &[CLAIM_ORIGIN], SY_38).await?;
        let head = append(&store, &[opaque(LOCAL, b"sy38-a-local", SY_38)?], SY_38).await?;
        let claim = EventId::new(own, positions_past(head, 3)?);
        let first = [shipped(
            CLAIM_ORIGIN,
            1,
            1_800_000_000_000,
            b"sy38-a-1",
            SY_38,
        )?];
        let second = [
            shipped(CLAIM_ORIGIN, 2, 1_800_000_000_001, b"sy38-a-2", SY_38)?,
            forged(claim, b"sy38-a-claim")?,
        ];
        let before = observe(&store, SY_38).await?;

        let refused = store
            .ingest(&[
                IngestGroup::new(&first, &[]),
                IngestGroup::new(&second, &[]),
            ])
            .await;

        ensure_refused(refused, claim, "a claim three positions past the head")?;
        ensure_unchanged(
            &store,
            &before,
            "an ingest refused for an unheld claim",
            SY_38,
        )
        .await?;
        for id in [first[0].id, second[0].id, claim] {
            ensure(!holds(&store, id, SY_38).await?, SY_38, || {
                format!("the refused ingest left {id} held")
            })?;
        }
        Ok(())
    }

    /// SY-38's second arrangement: the held echo.
    async fn a_held_echo_is_a_skip<F: IngestFixture>(fixture: &F) -> Result<(), Violation> {
        let store = fixture.connect().await;
        let own = own_identity(&store, SY_38).await?;
        append(&store, &[opaque(LOCAL, b"sy38-c-local", SY_38)?], SY_38).await?;
        let before = observe(&store, SY_38).await?;
        let held = before
            .log
            .last()
            .ok_or_else(|| Violation::new(SY_38, "the store holds nothing after an append"))?;
        ensure(held.id.store() == own, SY_38, || {
            format!(
                "a local append was minted as {}, not under the store's own identity {own}",
                held.id
            )
        })?;
        let echo = [ReplicatedEvent::new(
            held.id,
            held.recorded_at,
            held.event.clone(),
        )];

        let echoed = store.ingest(&[IngestGroup::new(&echo, &[])]).await;

        let echoed = echoed.map_err(|error| {
            Violation::new(
                SY_38,
                format!(
                    "the store refused an echo of {}, which it holds: {error}; a held own \
                     identity is a re-delivery, not a claim",
                    held.id
                ),
            )
        })?;
        ensure_counts(echoed, (0, 1, 0), "an echo of a held local event", SY_38)?;
        ensure_unchanged(&store, &before, "an echo of a held event", SY_38).await
    }

    /// SY-38's third arrangement: the claim the call's own compensation would
    /// hide, and the check that the store let the rule arrange it.
    async fn a_claim_the_compensation_would_hide<F: IngestFixture>(
        fixture: &F,
    ) -> Result<RuleOutcome, Violation> {
        let store = fixture.connect().await;
        let own = ensure_foreign(&store, &[CLAIM_ORIGIN], SY_38).await?;
        let head = append(&store, &[opaque(LOCAL, b"sy38-b-local", SY_38)?], SY_38).await?;
        let claimed = EventId::new(own, positions_past(head, 2)?);
        let first = [shipped(
            CLAIM_ORIGIN,
            11,
            1_800_000_000_011,
            b"sy38-b-1",
            SY_38,
        )?];
        let answer = [opaque(COMPENSATED, b"sy38-b-compensation", SY_38)?];
        let second = [
            shipped(CLAIM_ORIGIN, 12, 1_800_000_000_012, b"sy38-b-2", SY_38)?,
            forged(claimed, b"sy38-b-claim")?,
        ];
        let before = observe(&store, SY_38).await?;

        let refused = store
            .ingest(&[
                IngestGroup::new(&first, &answer),
                IngestGroup::new(&second, &[]),
            ])
            .await;

        ensure_refused(
            refused,
            claimed,
            "a claim on the position the call's compensation takes",
        )?;
        ensure_unchanged(
            &store,
            &before,
            "an ingest refused for a hidden claim",
            SY_38,
        )
        .await?;

        ingest(&store, &[IngestGroup::new(&first, &answer)], SY_38).await?;
        let log = read_all(&store, SY_38).await?;
        if held_once(&log, &answer[0], SY_38)?.id == claimed {
            Ok(RuleOutcome::Ran)
        } else {
            Ok(RuleOutcome::Skipped {
                capability: NO_HIDDEN_CLAIM,
                reason: NO_HIDDEN_CLAIM_REASON,
            })
        }
    }

    /// The position `count` past `head`.
    fn positions_past(head: SequencePosition, count: usize) -> Result<SequencePosition, Violation> {
        (0..count).try_fold(head, |position, _| {
            position
                .next()
                .ok_or_else(|| Violation::new(SY_38, "the store's head has no position past it"))
        })
    }

    /// An event claiming `id`, which the rule chose, carrying `data`.
    fn forged(id: EventId, data: &[u8]) -> Result<ReplicatedEvent, Violation> {
        Ok(ReplicatedEvent::new(
            id,
            RecordedAt::from_millis(1_800_000_000_000),
            opaque(LOCAL, data, SY_38)?,
        ))
    }

    /// `outcome` is the refusal naming `claim`, and states the `Stop` class.
    fn ensure_refused<E: core::error::Error + Classify>(
        outcome: Result<Ingested, IngestError<E>>,
        claim: EventId,
        arrangement: &str,
    ) -> Result<(), Violation> {
        let error = match outcome {
            Ok(ingested) => {
                return Err(Violation::new(
                    SY_38,
                    format!(
                        "the store accepted {arrangement} as {ingested:?}; {claim} claims its own \
                         identity at a position it did not hold, so the call must write nothing"
                    ),
                ));
            }
            Err(error) => error,
        };
        let named = match &error {
            IngestError::UnheldOwnIdentity { id, .. } => Some(*id),
            _ => None,
        };
        ensure(named == Some(claim), SY_38, || {
            format!("{arrangement} was refused as `{error}`, not as the unheld claim {claim}")
        })?;
        ensure(error.class() == FailureClass::Stop, SY_38, || {
            format!(
                "the refusal of {claim} states the class {:?}; an unheld own identity is Stop",
                error.class()
            )
        })
    }

    /// SY-30: an [`IngestGroup`] lands whole or not at all, even when the
    /// store fails between two of its rows.
    ///
    /// SY-30 rejects a receiver that, after a crash mid-ingest, holds four
    /// events of a seven-event batch. A conformant store decides every refusal
    /// before it writes, so the case no other rule reaches is a fault inside
    /// the write, and only the adapter can inject one:
    /// [`IngestFixture::MID_GROUP_FAULT`]. A fixture that declines it is
    /// reported [`Skipped`](RuleOutcome::Skipped) with its stated reason.
    ///
    /// Three arrangements, each on a fresh fixture, one per cut inside a
    /// four-row group of three foreign events and one compensation event:
    /// after the first, the second and the third row the store writes. Each
    /// appends a local event, so "unchanged" is not "empty", and ingests an
    /// unarmed control group of the same shape, which must land as three
    /// appended and one compensation. Then it arms the fault and ingests the
    /// armed group. The ingest must return `Err`. The log, head and watermark
    /// must be as they were, and the store must hold none of the group's
    /// events.
    ///
    /// On the ingest path a losing event and its compensation are one group,
    /// so a cut between them is the state SY-2 forbids a reader to see. The
    /// claim is SY-30's because SY-2 is frozen.
    ///
    /// # Rejects
    ///
    /// A store that decides the whole call and then writes it in separately
    /// committed chunks; one that commits a group's foreign rows and its
    /// compensation as two writes; one that rolls the group back and answers
    /// `Ok`, so a runner advances past a group that never landed; and a
    /// fixture whose arm does nothing. `tests/wrong_ingest_stores.rs` carries
    /// all four. A store that absorbs every fault its fixture can arm, and
    /// commits the group anyway, must decline the capability: this rule
    /// requires the armed ingest to fail.
    ///
    /// # Does not reject
    ///
    /// A store that commits group by group, each group whole. That is SY-38's
    /// mistake and its rule's to catch (`UnheldOwnIdentity` means nothing in
    /// the call was written), and this rule faults one group only.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-30 if the fixture cannot arm the fault, if the
    /// control group is refused or miscounted, if the armed ingest returns
    /// `Ok`, or if it leaves anything of the group behind.
    pub async fn ingest_group_is_atomic_under_a_mid_group_fault<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        if let Some(reason) = F::MID_GROUP_FAULT.reason() {
            return Ok(RuleOutcome::Skipped {
                capability: "MID_GROUP_FAULT",
                reason,
            });
        }
        // Every cut inside a four-row group, so the rule does not depend on
        // the store writing the compensation before or after the foreign rows.
        for after in 1..=3 {
            a_fault_inside_the_group(&open().await, after).await?;
        }
        Ok(RuleOutcome::Ran)
    }

    /// SY-30, the clause rule 1's arrangement reports under.
    const SY_30: &str = "SY-30";

    /// One arrangement of SY-30's rule: a group of three foreign rows and one
    /// compensation row, faulted while its `after + 1`-th row is written.
    async fn a_fault_inside_the_group<F: IngestFixture>(
        fixture: &F,
        after: usize,
    ) -> Result<(), Violation> {
        let store = fixture.connect().await;
        ensure_foreign(&store, &[ATOMIC_ORIGIN], SY_30).await?;
        append(&store, &[opaque(LOCAL, b"sy30-local", SY_30)?], SY_30).await?;
        // The control: the same shape, unarmed, lands whole.
        let control = [
            shipped(
                ATOMIC_ORIGIN,
                1,
                1_800_000_000_001,
                b"sy30-control-1",
                SY_30,
            )?,
            shipped(
                ATOMIC_ORIGIN,
                2,
                1_800_000_000_002,
                b"sy30-control-2",
                SY_30,
            )?,
            shipped(
                ATOMIC_ORIGIN,
                3,
                1_800_000_000_003,
                b"sy30-control-3",
                SY_30,
            )?,
        ];
        let control_answer = [opaque(COMPENSATED, b"sy30-control-compensation", SY_30)?];
        let landed = ingest(
            &store,
            &[IngestGroup::new(&control, &control_answer)],
            SY_30,
        )
        .await?;
        ensure_counts(landed, (3, 0, 1), "the unarmed control group", SY_30)?;

        let armed = [
            shipped(ATOMIC_ORIGIN, 4, 1_800_000_000_004, b"sy30-armed-1", SY_30)?,
            shipped(ATOMIC_ORIGIN, 5, 1_800_000_000_005, b"sy30-armed-2", SY_30)?,
            shipped(ATOMIC_ORIGIN, 6, 1_800_000_000_006, b"sy30-armed-3", SY_30)?,
        ];
        let answer = [opaque(COMPENSATED, b"sy30-armed-compensation", SY_30)?];
        let before = observe(&store, SY_30).await?;
        fixture.arm_mid_group_fault(after).await?;

        let outcome = store.ingest(&[IngestGroup::new(&armed, &answer)]).await;

        let row = after.saturating_add(1);
        ensure(outcome.is_err(), SY_30, || {
            format!(
                "the fixture armed a fault at row {row} of a four-row group and the ingest \
                 returned Ok; a fault that never fires shows nothing about what a failed group \
                 leaves, so a store that absorbs every fault must decline MID_GROUP_FAULT"
            )
        })?;
        ensure_unchanged(
            &store,
            &before,
            &format!("an ingest faulted at row {row} of one group"),
            SY_30,
        )
        .await?;
        for event in &armed {
            ensure(!holds(&store, event.id, SY_30).await?, SY_30, || {
                format!(
                    "an ingest faulted at row {row} of one group left {} held; a group lands \
                     whole or not at all",
                    event.id
                )
            })?;
        }
        Ok(())
    }

    /// SY-18: a store holds **every** event an ingest writes to the
    /// per-event ceilings it declares, not the head of each group, and an
    /// event over one refuses the whole call.
    ///
    /// SY-18 says an event that cannot land is discovered at ingest, so the
    /// refusal has to be a true one: [`IngestError::ExceedsStoreLimit`]
    /// naming the limit and the magnitude, class [`FailureClass::Park`], with
    /// nothing written. The rule reads the ceilings from the fixture's
    /// [`MAX_EVENT_DATA_LEN`](IngestFixture::MAX_EVENT_DATA_LEN),
    /// [`MAX_TAGS_PER_EVENT`](IngestFixture::MAX_TAGS_PER_EVENT) and
    /// [`MAX_METADATA_LEN`](IngestFixture::MAX_METADATA_LEN), and for each
    /// declared one, on a fresh fixture, after one local event:
    ///
    /// 1. **The control.** Two groups, the second carrying an event exactly
    ///    at the ceiling behind its head and a compensation whose second event
    ///    is exactly at it too, land as three appended and two compensations,
    ///    each sized event found by its bytes.
    /// 2. **Over, in the foreign events.** Two groups, the second's second
    ///    event one over the ceiling: refused, the log, head and watermark as
    ///    they were, and none of the three events held.
    /// 3. **Over, in the compensation.** One group whose compensation's second
    ///    event is one over: refused in the same way.
    ///
    /// A ceiling at or above [`MAX_PROVOKED_TAGS`]
    /// tags or [`MAX_PROVOKED_BATCH_BYTES`]
    /// bytes is not exercised, because the over-ceiling event is allocated
    /// whole (H-13). A fixture that leaves the rule nothing to exercise is
    /// reported [`Skipped`](RuleOutcome::Skipped) with
    /// [`NO_PER_EVENT_LIMITS`].
    ///
    /// # Rejects
    ///
    /// A store that holds only each group's first event to its ceilings; one
    /// that never checks the compensation it writes itself; and one that
    /// refuses an event exactly at a ceiling, which only the control sees.
    /// `tests/wrong_ingest_stores.rs` carries all three.
    ///
    /// # Does not reject
    ///
    /// A head-only check of the store's own identity. That is SY-38's rule's,
    /// whose unheld claim already sits behind a group's head, so a mutant
    /// that checked only each group's head for it would fail that rule too.
    /// Nor the batch limit, which is `Split`, not a fact about one event.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-18 if the control is refused or miscounted, or if
    /// an over-ceiling call is accepted, refused as anything but that limit
    /// and magnitude or with a class other than `Park`, or leaves anything
    /// behind. The wrong-arm message cites VT-25.
    pub async fn ingest_validates_every_event_not_the_head<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        let declared = [
            (
                StoreLimit::EventDataLen,
                F::MAX_EVENT_DATA_LEN,
                MAX_PROVOKED_BATCH_BYTES,
            ),
            (
                StoreLimit::TagsPerEvent,
                F::MAX_TAGS_PER_EVENT,
                MAX_PROVOKED_TAGS,
            ),
            (
                StoreLimit::MetadataLen,
                F::MAX_METADATA_LEN,
                MAX_PROVOKED_BATCH_BYTES,
            ),
        ];
        let mut exercised = false;
        for (limit, ceiling, cap) in declared {
            // Below the cap, so one over the ceiling is still inside it (H-13).
            let Some(ceiling) = ceiling.filter(|ceiling| *ceiling < cap) else {
                continue;
            };
            every_event_is_held_to(&open().await, limit, ceiling).await?;
            exercised = true;
        }
        Ok(if exercised {
            RuleOutcome::Ran
        } else {
            RuleOutcome::Skipped {
                capability: NO_PER_EVENT_LIMITS,
                reason: NO_PER_EVENT_LIMITS_REASON,
            }
        })
    }

    /// SY-18, the clause rule 2's arrangements report under.
    const SY_18: &str = "SY-18";

    /// SY-18's arrangements for one declared `ceiling` on `limit`.
    async fn every_event_is_held_to<F: IngestFixture>(
        fixture: &F,
        limit: StoreLimit,
        ceiling: usize,
    ) -> Result<(), Violation> {
        let over = ceiling
            .checked_add(1)
            .ok_or_else(|| Violation::new(SY_18, "the declared ceiling has no size past it"))?;
        let store = fixture.connect().await;
        ensure_foreign(&store, &[CEILING_ORIGIN], SY_18).await?;
        append(&store, &[opaque(LOCAL, b"sy18-local", SY_18)?], SY_18).await?;

        // The control: the same shapes, each sized event exactly at the
        // ceiling, land. Found by their bytes, never their identities.
        let head_group = [shipped(
            CEILING_ORIGIN,
            1,
            1_800_000_000_001,
            b"sy18-control-1",
            SY_18,
        )?];
        let at_ceiling = [
            shipped(
                CEILING_ORIGIN,
                2,
                1_800_000_000_002,
                b"sy18-control-2",
                SY_18,
            )?,
            sized_shipped(CEILING_ORIGIN, 3, AT_FOREIGN, limit, ceiling)?,
        ];
        let at_answer = [
            opaque(COMPENSATED, b"sy18-control-compensation", SY_18)?,
            sized(AT_COMPENSATION, limit, ceiling)?,
        ];
        let landed = ingest(
            &store,
            &[
                IngestGroup::new(&head_group, &[]),
                IngestGroup::new(&at_ceiling, &at_answer),
            ],
            SY_18,
        )
        .await?;
        ensure_counts(
            landed,
            (3, 0, 2),
            "two groups whose sized events are exactly at the ceiling",
            SY_18,
        )?;
        let log = read_all(&store, SY_18).await?;
        held_once(&log, &at_ceiling[1].event, SY_18)?;
        held_once(&log, &at_answer[1], SY_18)?;
        let before = observe(&store, SY_18).await?;

        // A: an event over the ceiling behind the second group's head, so a
        // store that holds only each group's first event to it writes it.
        let first = [shipped(
            CEILING_ORIGIN,
            4,
            1_800_000_000_004,
            b"sy18-a-1",
            SY_18,
        )?];
        let second = [
            shipped(CEILING_ORIGIN, 5, 1_800_000_000_005, b"sy18-a-2", SY_18)?,
            sized_shipped(CEILING_ORIGIN, 6, OVER_FOREIGN, limit, over)?,
        ];
        let refused = store
            .ingest(&[
                IngestGroup::new(&first, &[]),
                IngestGroup::new(&second, &[]),
            ])
            .await;
        let what = "a group whose foreign event is one over the ceiling";
        ensure_exceeds(refused, limit, over, what)?;
        ensure_unchanged(&store, &before, what, SY_18).await?;
        for id in [first[0].id, second[0].id, second[1].id] {
            ensure(!holds(&store, id, SY_18).await?, SY_18, || {
                format!("{what} was refused and left {id} held")
            })?;
        }

        // B: an event over the ceiling behind the head of a group's
        // compensation, which the store writes itself.
        let lone = [shipped(
            CEILING_ORIGIN,
            7,
            1_800_000_000_007,
            b"sy18-b-1",
            SY_18,
        )?];
        let answer = [
            opaque(COMPENSATED, b"sy18-b-compensation", SY_18)?,
            sized(OVER_COMPENSATION, limit, over)?,
        ];
        let refused = store.ingest(&[IngestGroup::new(&lone, &answer)]).await;
        let what = "a group whose compensation is one over the ceiling";
        ensure_exceeds(refused, limit, over, what)?;
        ensure_unchanged(&store, &before, what, SY_18).await?;
        ensure(!holds(&store, lone[0].id, SY_18).await?, SY_18, || {
            format!("{what} was refused and left {} held", lone[0].id)
        })
    }

    /// What a sized event's bytes are filled with. Never parsed (SY-35), and
    /// ASCII so a store that decodes a payload fails SY-12's rule and not this
    /// one.
    const FILLER: u8 = b'.';

    // The event types that tell the rule's sized events apart, since their
    // sized field is filler.
    const AT_FOREIGN: EventType = EventType::from_static("CeilingAtForeign");
    const AT_COMPENSATION: EventType = EventType::from_static("CeilingAtCompensation");
    const OVER_FOREIGN: EventType = EventType::from_static("CeilingOverForeign");
    const OVER_COMPENSATION: EventType = EventType::from_static("CeilingOverCompensation");

    /// An event of `event_type` whose `limit` field measures `len` in that
    /// limit's unit: `len` opaque bytes of data or metadata, or `len` distinct
    /// tags. Nothing else is set, so no other ceiling is approached.
    fn sized(event_type: EventType, limit: StoreLimit, len: usize) -> Result<Event, Violation> {
        let invalid = |error: &dyn core::fmt::Display| {
            Violation::new(SY_18, format!("the rule's own event is invalid: {error}"))
        };
        let data = if limit == StoreLimit::EventDataLen {
            vec![FILLER; len]
        } else {
            Vec::new()
        };
        let event = Event::new(event_type, data).map_err(|error| invalid(&error))?;
        match limit {
            StoreLimit::EventDataLen => Ok(event),
            StoreLimit::MetadataLen => Ok(event.with_metadata(vec![FILLER; len])),
            StoreLimit::TagsPerEvent => {
                let tags = (0..len)
                    .map(|i| Tag::new(format!("t:{i}")))
                    .collect::<Result<Tags, _>>()
                    .map_err(|error| invalid(&error))?;
                Ok(event.with_tags(tags))
            }
            // The batch limit is not about one event, and `StoreLimit` is
            // `#[non_exhaustive]`: the rule only ever builds the three above.
            _ => Err(Violation::new(
                SY_18,
                format!("the rule cannot size an event against the {limit} limit"),
            )),
        }
    }

    /// A foreign event from `origin` at origin `position`, sized by [`sized`].
    fn sized_shipped(
        origin: StoreId,
        position: u64,
        event_type: EventType,
        limit: StoreLimit,
        len: usize,
    ) -> Result<ReplicatedEvent, Violation> {
        let position = SequencePosition::new(position)
            .ok_or_else(|| Violation::new(SY_18, "the rule's origin position is zero"))?;
        Ok(ReplicatedEvent::new(
            EventId::new(origin, position),
            RecordedAt::from_millis(1_800_000_000_000),
            sized(event_type, limit, len)?,
        ))
    }

    /// `outcome` is the refusal of `len` against `limit`, and states `Park`.
    fn ensure_exceeds<E: core::error::Error + Classify>(
        outcome: Result<Ingested, IngestError<E>>,
        limit: StoreLimit,
        len: usize,
        arrangement: &str,
    ) -> Result<(), Violation> {
        let error = match outcome {
            Ok(ingested) => {
                return Err(Violation::new(
                    SY_18,
                    format!(
                        "the store accepted {arrangement} as {ingested:?}; it declares that \
                         ceiling, so every event an ingest writes is held to it, not the head of \
                         each group"
                    ),
                ));
            }
            Err(error) => error,
        };
        let named = match &error {
            IngestError::ExceedsStoreLimit {
                limit: refused,
                len: measured,
                ..
            } => Some((*refused, *measured)),
            _ => None,
        };
        ensure(named == Some((limit, len)), SY_18, || {
            format!(
                "{arrangement} was refused as `{error}`, not as the {limit} limit exceeded by \
                 {len}; VT-25 makes a capacity refusal one a runner can tell from a retry"
            )
        })?;
        ensure(error.class() == FailureClass::Park, SY_18, || {
            format!(
                "the refusal of {arrangement} states {:?}; a per-event ceiling is Park",
                error.class()
            )
        })
    }

    /// VT-36 on the ingest path: a store that declares a tags-per-batch
    /// ceiling holds the **whole call** to it, every foreign event and every
    /// compensation event of every group counted together, and refuses a call
    /// one tag over as [`IngestError::ExceedsStoreLimit`] naming
    /// [`StoreLimit::TagsPerBatch`] and the call's total, class
    /// [`FailureClass::Split`], with nothing written (ADR-0100). SY-18 is why
    /// the refusal has to be a true one.
    ///
    /// The rule reads the ceiling from the fixture's
    /// [`MAX_TAGS_PER_BATCH`](IngestFixture::MAX_TAGS_PER_BATCH), checks that
    /// it is at least the fixture's own
    /// [`MAX_TAGS_PER_EVENT`](IngestFixture::MAX_TAGS_PER_EVENT) and has a
    /// total past it, and then, on one fresh fixture, after one local event:
    ///
    /// 1. **The control.** Two groups whose tags, the second group's
    ///    compensation included, sum to exactly the ceiling, land: every
    ///    foreign event appended and both compensation events written.
    /// 2. **Over, spread across groups.** Two groups, each at or under the
    ///    ceiling on its own, one tag over it together: refused, the log,
    ///    head and watermark as they were, and no event of either held.
    /// 3. **Over, in the compensation alone.** One group whose foreign events
    ///    are at or under the ceiling and whose compensation takes the call
    ///    one tag over: refused in the same way.
    ///
    /// Tags are spread over many events, each one tag under a declared
    /// per-event ceiling, so no event approaches its own ceiling and a store
    /// off by one there fails SY-18's rule and not this one. A ceiling at or
    /// above [`MAX_PROVOKED_TAGS_PER_BATCH`] is not exercised, because the
    /// over-ceiling call is allocated whole (H-13). A fixture that declares
    /// no ceiling, or only one that large, is reported
    /// [`Skipped`](RuleOutcome::Skipped) with [`NO_TAGS_PER_BATCH_LIMIT`].
    ///
    /// # The call's length
    ///
    /// When the fixture also declares
    /// [`MAX_EVENTS_PER_BATCH`](IngestFixture::MAX_EVENTS_PER_BATCH), the rule
    /// checks VT-36's "reachable" half before it writes, as the event-store
    /// family checks it against that family's `MAX_EVENTS_PER_BATCH`:
    /// `ceiling + 1` tags must fit in that many events of at most
    /// `MAX_TAGS_PER_EVENT` tags, or the declaration is a violation. A
    /// reachable declaration whose over-ceiling call at the rule's spread is
    /// longer than the events ceiling is reported
    /// [`Skipped`](RuleOutcome::Skipped) with
    /// [`TAGS_PER_BATCH_PAST_THE_CALL_LENGTH_REASON`] rather than failed for
    /// the rule's margin.
    ///
    /// # Rejects
    ///
    /// A store that holds each group to the ceiling apart, the append path's
    /// check reused per group; one that counts the foreign events and never
    /// the compensation it writes itself; one that refuses a call exactly at
    /// the ceiling, which only the control sees; and one that refuses the
    /// total under the per-event limit, `Park`, so a runner parks a call that
    /// would have landed halved. `tests/wrong_ingest_stores.rs` carries all
    /// four.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of VT-36 if the declared ceiling is incoherent or
    /// unreachable under the declared call length, if the control is refused
    /// or miscounted, or if an over-ceiling call is
    /// accepted, refused as anything but that limit and total or with a class
    /// other than `Split`, or leaves anything behind. The wrong-arm message
    /// cites VT-25.
    pub async fn ingest_holds_the_call_to_its_tags_per_batch_ceiling<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        let skipped = RuleOutcome::Skipped {
            capability: NO_TAGS_PER_BATCH_LIMIT,
            reason: NO_TAGS_PER_BATCH_LIMIT_REASON,
        };
        let Some(ceiling) = F::MAX_TAGS_PER_BATCH else {
            return Ok(skipped);
        };
        // Coherence first, which allocates nothing, so a ceiling too large to
        // exercise is still held to its declaration.
        let per_event = batch_scope::per_event::<F>(ceiling)?;
        batch_scope::ensure_reachable::<F>(ceiling)?;
        // Below the cap, so one over the ceiling is still inside it (H-13).
        if ceiling >= MAX_PROVOKED_TAGS_PER_BATCH {
            return Ok(skipped);
        }
        if !batch_scope::fits_the_call::<F>(ceiling, per_event) {
            return Ok(RuleOutcome::Skipped {
                capability: NO_TAGS_PER_BATCH_LIMIT,
                reason: TAGS_PER_BATCH_PAST_THE_CALL_LENGTH_REASON,
            });
        }
        batch_scope::the_call_is_held_to(&open().await, ceiling, per_event).await?;
        Ok(RuleOutcome::Ran)
    }

    /// VT-24 on the ingest path: a store that declares an events-per-call
    /// ceiling holds the **whole call** to it, every foreign event and every
    /// compensation event of every group counted together, and refuses a call
    /// one event over as [`IngestError::ExceedsStoreLimit`] naming
    /// [`StoreLimit::EventsPerBatch`] and the call's length, with nothing
    /// written. `happenstance-sync` classifies that refusal
    /// [`FailureClass::Split`], so a runner halves the call.
    ///
    /// The ingest twin of `append_reports_exceeded_store_limits`'s batch
    /// branch, which holds the event-store fixture's `MAX_EVENTS_PER_BATCH`
    /// to one append. The rule reads the ceiling from the fixture's
    /// [`MAX_EVENTS_PER_BATCH`](IngestFixture::MAX_EVENTS_PER_BATCH) and then,
    /// on one fresh fixture, after one local event:
    ///
    /// 1. **The control.** Two groups whose events, the second group's two
    ///    compensation events included, number exactly the ceiling, land:
    ///    every foreign event appended and both compensation events written.
    /// 2. **Over, spread across groups.** Two groups, each at or under the
    ///    ceiling on its own, one event over it together: refused, the log,
    ///    head and watermark as they were, and no event of either held.
    /// 3. **Over, in the compensation alone.** One group whose foreign events
    ///    are under the ceiling and whose compensation takes the call one
    ///    event over: refused in the same way.
    ///
    /// No event is tagged and each carries a few bytes, so no other ceiling
    /// is approached. A ceiling at or above [`MAX_PROVOKED_BATCH_EVENTS`] is
    /// not exercised, because the over-ceiling call is allocated whole
    /// (H-13). A fixture that declares no ceiling, or only one that large, is
    /// reported [`Skipped`](RuleOutcome::Skipped) with
    /// [`NO_EVENTS_PER_BATCH_LIMIT`].
    ///
    /// # Not checked: the floor
    ///
    /// VT-24's floor of 128 is
    /// [`bulk_ingest_is_idempotent_in_bounded_round_trips`]'s, as on the append
    /// path it is `store_accepts_the_guaranteed_minimum_batch_size`'s and not
    /// the batch branch's. A ceiling declared under the floor is held to its
    /// declaration here and fails that rule. Only a ceiling under four, too
    /// short for the control's shape, is a violation of this one.
    ///
    /// # Rejects
    ///
    /// A store that holds each group to the ceiling apart; one that counts
    /// the foreign events and never the compensation it writes itself; one
    /// that refuses a call exactly at the ceiling, which only the control
    /// sees; and one that writes the call and then refuses it.
    /// `tests/wrong_ingest_stores.rs` carries all four.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of VT-24 if the declared ceiling is under four, if the
    /// control is refused or miscounted, or if an over-ceiling call is
    /// accepted, refused as anything but that limit and length, or leaves
    /// anything behind. The wrong-arm message cites VT-25.
    pub async fn ingest_holds_the_call_to_its_events_per_batch_ceiling<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        // Below the cap, so one over the ceiling is still inside it (H-13).
        let Some(ceiling) =
            F::MAX_EVENTS_PER_BATCH.filter(|ceiling| *ceiling < MAX_PROVOKED_BATCH_EVENTS)
        else {
            return Ok(RuleOutcome::Skipped {
                capability: NO_EVENTS_PER_BATCH_LIMIT,
                reason: NO_EVENTS_PER_BATCH_LIMIT_REASON,
            });
        };
        batch_length::ensure_locatable(ceiling)?;
        batch_length::the_call_is_held_to(&open().await, ceiling).await?;
        Ok(RuleOutcome::Ran)
    }

    /// SY-2: a reader never observes the losing event of an adjudicated
    /// conflict held without the compensation that resolves it, even while
    /// the ingest that lands the two is in flight.
    ///
    /// One store takes a claim on a seat from one foreign origin, then a
    /// conflicting claim from another. The rule plays the runner above it,
    /// mounting the seat family's merge rule through the shipped
    /// `runner::Adjudicate` hook, which reads the store through a second
    /// handle and answers the second claim with a reversal. The claim and its
    /// reversal are handed to the store as the runner hands them: one
    /// [`IngestGroup`]. While that ingest is pending, the rule reads the log
    /// through the second handle, in the same task, each time the ingest
    /// yields. No read may show the losing claim without its reversal. The
    /// ingest must count one appended and one compensation, and a read after
    /// it must show both. Both are found by type and bytes, never decoded
    /// (SY-35), and each observation is one read of the log, so a faithful
    /// store that commits both between two reads is not mistaken for one that
    /// showed only one of them.
    ///
    /// The runner's half is structural. The hook decides and never writes, and
    /// the runner lands each group with its compensation in one
    /// `IngestGroup`, so the runner cannot write a compensation apart from its
    /// claim (`happenstance-sync`'s `runner::adjudicate`). What remains is the
    /// store's half: given the two in one group, it must not let a reader in
    /// between them.
    ///
    /// # Rejects
    ///
    /// Compensate-after-commit inside the store, the in-call form of the shape
    /// SY-2's `Rejects` names (which writes the compensation after ingest has
    /// returned, and has no mutant here):
    /// it commits the losing event, awaits, and only then commits the
    /// compensation, as an adapter does that writes a group's foreign rows
    /// and its compensation as two statements outside one transaction.
    /// Nothing fails and the log is right once the call returns, so only a
    /// reader inside the gap sees it, and SY-30's rule reaches it only when
    /// the fixture can arm a fault there. `tests/wrong_ingest_stores.rs`
    /// carries it, and asserts that every other rule passes it.
    ///
    /// A store that holds the compensation back for a later write is read
    /// unresolved after the ingest too, but it is not this rule's alone: every
    /// rule that reads back after an ingest sees it, so it proves nothing
    /// about this one and has no mutant here.
    ///
    /// # Does not reject
    ///
    /// A store that commits the two apart **without yielding** between the
    /// writes. A reader in the same task cannot be scheduled into a gap the
    /// store never opens, and a reader on another thread is not something
    /// every emitter has. SY-30's rule owns that shape, through the fault its
    /// fixture arms. That includes a store that writes the loser and its
    /// compensation as **two synchronous autocommit statements** with no await
    /// between them: it passes here, and the gap between the two commits is
    /// still SY-30's armed fault to find (#527).
    ///
    /// # What the fixture must allow
    ///
    /// The reader runs in the ingest's own task, so a read on a second handle
    /// must make progress while an ingest is suspended. A store that holds a
    /// synchronous lock (a `RefCell` borrow, a `std::sync::Mutex` guard) across
    /// an await in its ingest makes the rule hang or panic rather than report
    /// a [`Violation`]; it is a fixture obligation, because the rule has no
    /// runtime to bound the read with.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-2 if the store cannot say who it is, refuses or
    /// miscounts an ingest, does not show a second handle the claim it just
    /// took, or is read holding the losing claim without its reversal, during
    /// the ingest or after it.
    pub async fn the_losing_event_is_never_read_unresolved<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        resolution::a_reader_never_sees_the_loser_alone(&open).await?;
        Ok(RuleOutcome::Ran)
    }

    /// SY-7: a compensation is written only by the store the assignment names
    /// the fact family's adjudicator, and filed under that store's own
    /// identity, which is how a log records who authored it.
    ///
    /// Two stores each take the same pair of conflicting claims on one seat,
    /// from two foreign origins, in opposite orders. The rule plays the runner
    /// above them and holds the assignment: the first store adjudicates the
    /// seat family and the second does not. Where the runner finds the pulled
    /// claim's guard matched by what the store holds (SY-6's evidence), it
    /// hands the adjudicator a reversal to write with the claim, in one group,
    /// and hands the other store the claim alone. Read back, the adjudicator's
    /// log holds one reversal, carrying the adjudicator's identity, and the
    /// other store's holds none. Reversals are found by type, never decoded.
    ///
    /// # Rejects
    ///
    /// A store that mints a compensation under an incarnation it never read,
    /// a placeholder, rather than its own identity: its log then says a store
    /// nobody assigned authored the reversal, and every such store files every
    /// compensation under that one identity, so two stores' reversals at one
    /// position collapse into one when they meet, which is SY-7's marker's
    /// escape reached by losing an event. `tests/wrong_ingest_stores.rs`
    /// carries it, and asserts SY-38's rule reports its compensation-hidden
    /// half skipped against it, since the compensation is not where its own
    /// identity would put it.
    ///
    /// # Does not reject
    ///
    /// **Every peer adjudicating**, the wrong implementation SY-7 names. That
    /// is a runner configuration, so the rule plays the runner, mounting the
    /// shipped `runner::Adjudicate` hook on the adjudicator and
    /// `runner::Accept` on the other, and always honours the assignment. A
    /// runner that adjudicates under `Accept` is rejected in
    /// `happenstance-sync`'s `tests/runner/wrong_runners.rs` (#450). The
    /// configuration SY-7 forbids is run by the clause's falsification test,
    /// in this crate's own tests, where two adjudicators answer one conflict
    /// twice and reverse opposite claims.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-7 if the fixture gives both stores one identity,
    /// if a store refuses or miscounts an ingest, or if either log holds a
    /// reversal its store was not assigned, lacks the one it was, or files it
    /// under another identity.
    pub async fn only_the_adjudicator_compensates<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        let conflict =
            adjudication::take_the_conflicting_pair(&open, adjudication::Assignment::Adjudicator)
                .await?;
        adjudication::judge(&conflict).await?;
        Ok(RuleOutcome::Ran)
    }

    /// SY-10: the runner may give each direction of one edge its own merge
    /// rule, and a store takes what each direction hands it, judging nothing
    /// itself.
    ///
    /// Two walks over two stores each, both played by one runner that holds a
    /// merge rule per direction. Every claim is decided under the guard "no
    /// claim on this seat", and travels with it only where a real runner would
    /// send it: a local append records no guard (SY-6), so an end's own claim
    /// travels unguarded, and an ingested claim keeps the guard it arrived
    /// under (SY-30). The hub adjudicates by fact family (SY-35), never by a
    /// guard.
    ///
    /// * **Hub and spoke**, in the shipped `Edge::step`'s order, pull before
    ///   push. The hub holds another spoke's claim, ingested under its
    ///   origin's guard. The spoke appends its own. It pulls the other claim,
    ///   whose guard its own log breaks, and takes it unjudged: one event, no
    ///   reversal. It pushes its own and the hub adjudicates it, writing the
    ///   claim with its reversal (SY-7). The spoke pulls the reversal. Both
    ///   logs end with the two claims and the hub's one reversal, and the
    ///   spoke still holds its own claim under its own identity (E2E-45).
    /// * **Peer to peer.** Each peer appends its own claim. Neither
    ///   adjudicates the family on this edge, so each takes the other's claim
    ///   unjudged. Both logs end with the two claims and no reversal.
    ///
    /// Every ingest's counts must be what the runner handed the store, and
    /// every log is compared by type and bytes, never decoded (SY-35).
    ///
    /// # Rejects
    ///
    /// A store with the merge rule built in: it answers a group whose
    /// travelling guard its log breaks with a reversal of its own, in the
    /// same write. As a spoke it judges the guarded claim the hub sends,
    /// which is SY-10's falsifier, and writes a reversal no direction asked
    /// for. `tests/wrong_ingest_stores.rs` carries it.
    ///
    /// And a store that gives up its own fact when a peer's claim on the same
    /// seat arrives, as an upsert keyed by the fact family does: it re-mints
    /// its own claim under a new identity, so every log still compares equal
    /// by type and bytes, and only the check that each end still holds its
    /// own claim under its own identity sees it. `tests/wrong_ingest_stores.rs`
    /// carries it too.
    ///
    /// # Does not reject
    ///
    /// **A runner that forces one rule on both directions.** The rule plays
    /// the runner, mounting each direction's merge rule through the shipped
    /// `runner::Adjudicate` hook, and always honours each direction's. That
    /// configuration, the hub's rule on the spoke, is the clause's
    /// falsification test, in this crate's own tests: it leaves no claim to
    /// the seat standing. The shipped runner's half is checked in
    /// `happenstance-sync`'s `tests/runner/wrong_runners.rs` (#450): an edge
    /// judges only what it pulls, by the rule it was given, and never what it
    /// pushes; a `StoreSyncPeer` judges what it is pushed.
    ///
    /// **A spoke rolled back on a refused push (SY-34).** The walk plays no
    /// refusal (SY-33), because the store is never told of one: a declined
    /// push is the far peer's answer to `SyncPeer::push`, and every port the
    /// runner holds over the store only adds events, so the rollback cannot be
    /// written through them and no store could fail a check at the refusal.
    /// The runner's half is held in `happenstance-sync`'s runner tests:
    /// `tests/runner/directions.rs`, whose declined step keeps the spoke's own
    /// claim, and `tests/runner/main.rs`'s
    /// `a_refused_push_keeps_the_log_and_the_watermark_and_records_the_class`.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-10 if the fixture gives both stores of an edge one
    /// identity, if a store cannot say who it is, refuses its own claim or an
    /// ingest, miscounts one, or ends holding other facts than its edge's
    /// rules leave, or without its own claim.
    pub async fn directional_merge_rules_compose<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        let hub = topology::hub_and_spoke(&open, topology::HUB_AND_SPOKE).await?;
        topology::judge(&hub, &topology::hub_and_spoke_facts()).await?;
        let peers = topology::peer_to_peer(&open, topology::PEER_TO_PEER).await?;
        topology::judge(&peers, &topology::peer_to_peer_facts()).await?;
        Ok(RuleOutcome::Ran)
    }

    /// SY-14: a pulled batch lands in **one** ingest call, however many of
    /// its events the store already holds, and the same call again changes
    /// nothing. With VT-24 on the ingest path: the call is
    /// [`MIN_SUPPORTED_EVENTS_PER_BATCH`](happenstance_core::MIN_SUPPORTED_EVENTS_PER_BATCH)
    /// foreign events, the push the minimum peer declares it takes, and every
    /// store takes it.
    ///
    /// One origin numbers 128 events 1 to 128, each with bytes of its own and
    /// no tags, in seven groups of 1, 3, 4, 8, 16, 32 and 64. A first call
    /// delivers every third event and the last, 44 in all, each in the group
    /// it travels in: the first group whole, every other in part, and held
    /// events past the first half of the call. Then the whole batch arrives in
    /// one call. It must land, counted 84 appended and 44 skipped, leaving
    /// each event held once, found by its bytes, and every row the first call
    /// wrote still held with its identity, time and bytes. The same call again
    /// is 128 skips and leaves the log, head and watermark as they were.
    ///
    /// The round trip the clause bounds is the `ingest` call: one per pulled
    /// batch, which is all the port can see. How many requests an adapter
    /// spends inside one call is its own to pin, and CF-33 leaves request
    /// counting to it: `happenstance-neon` pins one request per push.
    ///
    /// # Rejects
    ///
    /// A store that consults what it holds for the first 64 foreign events of
    /// a call only, as one that sends one chunk of identities and forgets to
    /// loop does, and writes a held event past the chunk again; SY-12's
    /// three-event call cannot see it. And a store whose ingest refuses a
    /// call of more than 64 events as over its batch limit, which refuses
    /// the minimum peer's push. `tests/wrong_ingest_stores.rs` carries both.
    ///
    /// # Does not reject
    ///
    /// An adapter that spends one request per event inside one `ingest`
    /// call. No port method sees a request, so that is the adapter's own
    /// test, as `happenstance-neon`'s scripted request count is.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-14 if the store refuses a call or miscounts it,
    /// or holds other than each event once with the first call's rows
    /// unchanged, or if the re-delivery changes anything; of VT-24 if a call
    /// is refused as over a capacity limit.
    pub async fn bulk_ingest_is_idempotent_in_bounded_round_trips<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        let fixture = open().await;
        bulk::the_floor_lands_once(&fixture.connect().await).await?;
        Ok(RuleOutcome::Ran)
    }

    /// SY-40: an event removed from the store outside the port, offered
    /// again, is skipped as held: never appended a second time, and never
    /// refused as an unheld own identity. A claim on an identity the store
    /// never held is still refused (SY-38).
    ///
    /// Nothing in the port removes an event, so the removal is the fixture's:
    /// [`IngestFixture::REMOVAL`]. A fixture that declines it is reported
    /// [`Skipped`](RuleOutcome::Skipped) with its stated reason. Four
    /// arrangements, three fixtures, every removed position one the store
    /// assigned and every event found by its bytes:
    ///
    /// 1. **A removed foreign event.** Three foreign events land, one group
    ///    each, and the middle one is removed. The same three groups again,
    ///    through the handle connected before the removal and then through one
    ///    connected after it, are each three skips that change neither the log,
    ///    the head nor the watermark, and the removed event stays unheld.
    /// 2. **A removed own event.** Two local appends, and the first is removed.
    ///    Its echo, in one group beside a new foreign event, is accepted: the
    ///    foreign event lands, the echo is skipped, and it stays unheld.
    /// 3. **SY-38 still fires.** On the same store, a claim three positions
    ///    past the head, which the store never minted, heading a call with a
    ///    foreign event behind it, refuses the whole call as
    ///    [`IngestError::UnheldOwnIdentity`] naming it, and writes nothing.
    /// 4. **No compensation for nothing.** Two foreign events land, one group
    ///    each, and the first is removed. One group re-delivering both,
    ///    carrying a compensation, is two skips and writes nothing (SY-11).
    ///
    /// # Rejects
    ///
    /// A store that dedupes only against what it holds, which re-admits a
    /// removed foreign event at the tail, the shape every adapter shipped in
    /// `0.7.0` (#483); one that refuses a removed own event as an unheld claim
    /// and wedges its edge (#484); one that skips every unheld own claim, so a
    /// restored store is no longer caught; one that keeps its record per
    /// handle, so a handle connected later re-admits what was removed; and one
    /// that writes a group's compensation because one of its events is not
    /// held. And, for SY-42, one that reports a removed identity as held with
    /// different content, because it looks for an identical row and finds
    /// none. `tests/wrong_ingest_stores.rs` carries all six.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-40 if the fixture removes nothing or the wrong
    /// events, if a re-delivery appends, compensates or changes the store, if
    /// the echo is refused or miscounted, or if the claim never held is not
    /// refused whole; and of SY-42 if a removed identity is reported as reused.
    pub async fn a_removed_event_is_not_readmitted<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        if let Some(reason) = F::REMOVAL.reason() {
            return Ok(RuleOutcome::Skipped {
                capability: "REMOVAL",
                reason,
            });
        }
        removal::a_removed_foreign_event(&open().await).await?;
        removal::a_removed_own_event(&open().await).await?;
        removal::a_removed_group_writes_no_compensation(&open().await).await?;
        Ok(RuleOutcome::Ran)
    }

    /// SY-42: an event whose identity the store holds with **different**
    /// content is skipped and its identity reported, every one of them, and
    /// the call is not refused for it.
    ///
    /// Two events carry one identity when a store goes back past events it has
    /// synced and then appends. Three arrangements, two fixtures:
    ///
    /// 1. **One field at a time.** Seven foreign events land. Offered again
    ///    unchanged, they are seven skips and nothing is reported. Offered with
    ///    six of them altered, each in one field (payload, type, metadata, tag,
    ///    recorded time by a millisecond, metadata where none was held), beside
    ///    the seventh unaltered and a new event, all six are reported, the new
    ///    event lands, and what was held stays as it was.
    /// 2. **The store's own identity.** One of two local appends comes back
    ///    under another payload, beside a true echo of the other: two skips,
    ///    one reported, and no refusal, because the identity is held (SY-38).
    /// 3. **Twice in one call.** Two new identities, each offered twice with
    ///    different content, once within a group and once across two. The first
    ///    of each lands and both identities are reported.
    ///
    /// # Rejects
    ///
    /// A store that skips in silence, the shape every adapter shipped in
    /// `0.8.0` (#572); one that refuses the call, which halts an edge over an
    /// event nothing can repair; one that reports only the first; one that
    /// compares a rounded time, and so reports a true re-delivery; one that
    /// compares the payload alone; one that compares only with what it held
    /// when the call began; and one that overwrites the event it holds.
    /// `tests/wrong_ingest_stores.rs` carries all seven.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-42 if the call is refused or miscounted, if the
    /// report is not exactly the identities that differ, or if an event already
    /// held changes.
    pub async fn a_reused_identity_is_skipped_and_reported<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        divergence::each_field_that_differs(&open().await).await?;
        divergence::an_own_identity_and_a_repeat(&open().await).await?;
        Ok(RuleOutcome::Ran)
    }

    /// ES-25: a guard is checked against an ingest racing it, not only against
    /// other appends.
    ///
    /// On each of 32 seats, one append writes `SeatHeld`, guarded by *no
    /// `SeatTaken` here yet*, while a second handle ingests a peer's
    /// `SeatTaken`. ES-25 does not ask how the matching event came to be
    /// written, so the guarded append may commit only below the pulled event.
    /// SY-1 is untouched: the ingest is never refused, and it is the append
    /// that must give way.
    ///
    /// # Rejects
    ///
    /// A store that checks a guard, awaits, and writes on the verdict it
    /// reached before the await, with nothing to stop an ingest landing in
    /// between; and, in particular, a store that relies on `SERIALIZABLE` for
    /// its guards and ingests at `READ COMMITTED`, which PostgreSQL does not
    /// track conflicts for. `tests/wrong_ingest_stores.rs` carries it.
    ///
    /// # Does not reject
    ///
    /// A broken store on a schedule where the two never overlapped. Both run
    /// in one task and interleave where each awaits. The append goes first on
    /// half the seats and the ingest on the other half, and the seats are many
    /// because a store behind a network does not time any two alike.
    ///
    /// Nor a store that refuses the second writer as busy instead of making it
    /// wait, which is conformant (ES-43).
    ///
    /// # Errors
    ///
    /// A [`Violation`] of ES-25 if the store cannot say who it is, fails a
    /// write for any reason but a conflict or a transient refusal, never lands
    /// an ingest, loses one it counted, or holds a guarded append above an
    /// event its guard forbids.
    pub async fn a_guard_holds_against_a_concurrent_ingest<F: IngestFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        guarded_append::no_guard_is_overtaken_by_an_ingest(&open).await?;
        Ok(RuleOutcome::Ran)
    }

    /// What a refused or skipped ingest must leave as it found it.
    #[derive(Debug, PartialEq)]
    struct Observed {
        log: Vec<SequencedEvent>,
        head: Option<SequencePosition>,
        watermark: Watermark,
    }

    async fn observe<S: EventStore + IngestStore>(
        store: &S,
        clause: &'static str,
    ) -> Result<Observed, Violation> {
        Ok(Observed {
            log: read_all(store, clause).await?,
            head: head(store, clause).await?,
            watermark: watermark(store, clause).await?,
        })
    }

    /// The store's log, head and watermark are `before`'s after `what`.
    async fn ensure_unchanged<S: EventStore + IngestStore>(
        store: &S,
        before: &Observed,
        what: &str,
        clause: &'static str,
    ) -> Result<(), Violation> {
        let after = observe(store, clause).await?;
        ensure(after == *before, clause, || {
            format!(
                "{what} changed the store: it held {} events at head {:?} before and holds {} at \
                 head {:?} after, or its watermark moved",
                before.log.len(),
                before.head,
                after.log.len(),
                after.head
            )
        })
    }

    /// Whether the store holds `id`.
    async fn holds<S: EventStore>(
        store: &S,
        id: EventId,
        clause: &'static str,
    ) -> Result<bool, Violation> {
        store.contains_event_id(id).await.map_err(|error| {
            Violation::new(
                clause,
                format!("the store refused contains_event_id: {error}"),
            )
        })
    }

    /// The store's own identity, or a violation of `clause` when it cannot
    /// read it: a rule must not arrange a claim, or call an origin foreign,
    /// against an identity the store never stated.
    async fn own_identity<S: IngestStore>(
        store: &S,
        clause: &'static str,
    ) -> Result<StoreId, Violation> {
        store.store_id().await.map_err(|error| {
            Violation::new(
                clause,
                format!("the store could not read its own identity: {error}"),
            )
        })
    }

    /// Every origin a rule uses is foreign to the store under test, or the
    /// rule would be testing SY-38 by accident. Answers the store's own
    /// identity, which the SY-38 arrangements claim.
    async fn ensure_foreign<S: IngestStore>(
        store: &S,
        origins: &[StoreId],
        clause: &'static str,
    ) -> Result<StoreId, Violation> {
        let own = own_identity(store, clause).await?;
        ensure(!origins.contains(&own), clause, || {
            format!(
                "the fixture's store has the incarnation {own}, which this rule uses as a \
                 foreign origin; a fixture must give each store a fresh one"
            )
        })?;
        Ok(own)
    }

    /// A foreign event from `origin` at origin `position`, recorded at
    /// `millis`, carrying `data` as opaque bytes.
    fn shipped(
        origin: StoreId,
        position: u64,
        millis: i64,
        data: &[u8],
        clause: &'static str,
    ) -> Result<ReplicatedEvent, Violation> {
        let position = SequencePosition::new(position)
            .ok_or_else(|| Violation::new(clause, "the rule's origin position is zero"))?;
        Ok(ReplicatedEvent::new(
            EventId::new(origin, position),
            RecordedAt::from_millis(millis),
            opaque(SHIPPED, data, clause)?,
        ))
    }

    /// An event of `event_type` whose data is `data`, never parsed (SY-35).
    fn opaque(
        event_type: EventType,
        data: &[u8],
        clause: &'static str,
    ) -> Result<Event, Violation> {
        Event::new(event_type, data.to_vec()).map_err(|error| {
            Violation::new(clause, format!("the rule's own event is invalid: {error}"))
        })
    }

    /// Ingests `groups`, which the store must accept.
    async fn ingest<S: IngestStore>(
        store: &S,
        groups: &[IngestGroup<'_>],
        clause: &'static str,
    ) -> Result<Ingested, Violation> {
        store.ingest(groups).await.map_err(|error| {
            Violation::new(
                clause,
                format!("the store refused an ingest it must accept: {error}"),
            )
        })
    }

    /// [`UNDECODABLE`] followed by `suffix`, so each event's bytes are its own.
    fn undecodable_bytes(suffix: u8) -> Vec<u8> {
        let mut bytes = UNDECODABLE.to_vec();
        bytes.push(suffix);
        bytes
    }

    /// A foreign event from `origin` whose data and metadata are both
    /// undecodable, tagged so a content comparison has a tag to compare too.
    fn undecodable(
        origin: StoreId,
        position: u64,
        suffix: u8,
        clause: &'static str,
    ) -> Result<ReplicatedEvent, Violation> {
        let mut event = shipped(
            origin,
            position,
            1_800_000_000_000,
            &undecodable_bytes(suffix),
            clause,
        )?;
        event.event = event
            .event
            .with_metadata(undecodable_bytes(suffix.wrapping_add(0x80)))
            .with_tags([Tag::from_static("item:undecodable")].into_iter().collect());
        Ok(event)
    }

    /// The ingest counted `expected`, or a violation naming
    /// `what` was ingested.
    fn ensure_counts(
        Ingested {
            appended,
            skipped,
            compensated,
            ..
        }: Ingested,
        expected: (usize, usize, usize),
        what: &str,
        clause: &'static str,
    ) -> Result<(), Violation> {
        let got = (appended, skipped, compensated);
        ensure(got == expected, clause, || {
            format!(
                "{what} was counted as (appended, skipped, compensated) {got:?}; it should be \
                 {expected:?}"
            )
        })
    }

    /// The store's head.
    async fn head<S: EventStore>(
        store: &S,
        clause: &'static str,
    ) -> Result<Option<SequencePosition>, Violation> {
        store
            .head()
            .await
            .map_err(|error| Violation::new(clause, format!("the store refused its head: {error}")))
    }

    /// Appends `events` locally, without a condition, and returns the last
    /// position the store assigned.
    async fn append<S: EventStore>(
        store: &S,
        events: &[Event],
        clause: &'static str,
    ) -> Result<SequencePosition, Violation> {
        store.append(events, None).await.map_err(|error| {
            Violation::new(clause, format!("the store refused a local append: {error}"))
        })
    }

    /// The one event in `log` whose bytes are `written`'s, found without its
    /// identity.
    fn held_once<'log>(
        log: &'log [SequencedEvent],
        written: &Event,
        clause: &'static str,
    ) -> Result<&'log SequencedEvent, Violation> {
        let mut matching = log.iter().filter(|row| row.event == *written);
        match (matching.next(), matching.next()) {
            (Some(landed), None) => Ok(landed),
            (found, _) => Err(Violation::new(
                clause,
                format!(
                    "an event of type {} was written once and is held {}",
                    written.event_type(),
                    if found.is_some() {
                        "more than once"
                    } else {
                        "nowhere"
                    }
                ),
            )),
        }
    }

    /// Every event the store holds, in position order.
    async fn read_all<S: EventStore>(
        store: &S,
        clause: &'static str,
    ) -> Result<Vec<SequencedEvent>, Violation> {
        collect(store.read(&Query::all(), ReadOptions::new()))
            .await
            .map_err(|error| {
                Violation::new(
                    clause,
                    format!("the store refused a read of its log: {error}"),
                )
            })
    }

    /// The store's watermark.
    async fn watermark<S: IngestStore>(
        store: &S,
        clause: &'static str,
    ) -> Result<Watermark, Violation> {
        store.watermark().await.map_err(|error| {
            Violation::new(clause, format!("the store refused its watermark: {error}"))
        })
    }
}

/// Hands the complete ingest rule set to `$callback`.
///
/// This family's single enumeration. `$callback` is the path of a macro that
/// accepts a comma-separated list of identifiers, and it is invoked once, with
/// every rule in [`ingest_rules`].
///
/// # Examples
///
/// ```
/// macro_rules! rule_names {
///     ($($name:ident),* $(,)?) => { [ $( stringify!($name) ),* ] };
/// }
///
/// let names = happenstance_sync_testkit::for_each_ingest_store_rule!(rule_names);
/// assert!(names.contains(&"ingest_preserves_origin_identity"));
/// assert!(names.contains(&"an_unheld_own_identity_stops_the_ingest"));
/// ```
#[macro_export]
macro_rules! for_each_ingest_store_rule {
    // Raw token trees rather than `$cb:path`, for the reason the event-store
    // family's enumeration records: a parsed `path` cannot sit in callee
    // position inside an expression.
    ($($callback:tt)+) => {
        $($callback)+! {
            // --- An ingested event keeps its origin's identity (VT-5) -------
            ingest_preserves_origin_identity,

            // --- An ingested event keeps its origin's recorded time (VT-9) --
            ingest_preserves_the_recorded_time,

            // --- An ingested event lands at the tail (SY-5) -----------------
            ingested_events_land_above_the_local_head,

            // --- Each store keeps its own arrival order (SY-19) -------------
            two_peers_disagree_on_total_order,

            // --- Dedupe is by identity, never content (SY-12, SY-11) --------
            dedupe_reaches_identity_without_decoding,

            // --- An unheld own identity stops the ingest (SY-38) ------------
            an_unheld_own_identity_stops_the_ingest,

            // --- A group lands whole under a fault (SY-30) ------------------
            ingest_group_is_atomic_under_a_mid_group_fault,

            // --- Every event is held to the declared ceilings (SY-18) -------
            ingest_validates_every_event_not_the_head,

            // --- A call is held to its tags-per-batch ceiling (VT-36, SY-18) -
            ingest_holds_the_call_to_its_tags_per_batch_ceiling,

            // --- A call is held to its events-per-call ceiling (VT-24) ------
            ingest_holds_the_call_to_its_events_per_batch_ceiling,

            // --- A reader never sees the loser unresolved (SY-2) -------------
            the_losing_event_is_never_read_unresolved,

            // --- Only the assigned adjudicator compensates (SY-7) ------------
            only_the_adjudicator_compensates,

            // --- Each direction of an edge keeps its own merge rule (SY-10) -
            directional_merge_rules_compose,

            // --- A pulled batch at VT-24's floor lands in one call (SY-14) --
            bulk_ingest_is_idempotent_in_bounded_round_trips,

            // --- A removed event is not taken back (SY-40) -----------------
            a_removed_event_is_not_readmitted,

            // --- A reused identity is skipped and reported (SY-42) ---------
            a_reused_identity_is_skipped_and_reported,

            // --- A guard is checked against an ingest too (ES-25) -----------
            a_guard_holds_against_a_concurrent_ingest,
        }
    };
}

/// Emits one `#[tokio::test]` per ingest rule.
///
/// The caller's crate needs `tokio` with `macros` and `rt` in its
/// `dev-dependencies`. The default emitter of
/// [`ingest_store_conformance!`](crate::ingest_store_conformance).
#[macro_export]
macro_rules! emit_ingest_tokio {
    ($($name:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $name() -> ::core::result::Result<(), $crate::Violation> {
                $crate::__private::ingest_rules::$name(__ingest_fixture)
                    .await?
                    .report(::core::stringify!($name));
                Ok(())
            }
        )*
    };
}

/// Emits one plain `#[test]` per ingest rule, driven by
/// [`happenstance_testkit::block_on`].
///
/// No runtime and no `Send` bound, so this is the harness a `!Send` store runs
/// under.
#[macro_export]
macro_rules! emit_ingest_blocking {
    ($($name:ident),* $(,)?) => {
        $(
            #[test]
            fn $name() -> ::core::result::Result<(), $crate::Violation> {
                $crate::__private::block_on(
                    $crate::__private::ingest_rules::$name(__ingest_fixture),
                )?
                .report(::core::stringify!($name));
                Ok(())
            }
        )*
    };
}

/// Emits one `#[wasm_bindgen_test]` per ingest rule.
///
/// The caller's crate needs `wasm-bindgen-test` in its `dev-dependencies`,
/// gated on `cfg(target_arch = "wasm32")`. A skip is logged through
/// `console_log!` rather than reported on stdout, which writes nowhere on that
/// target: [`emit_sync_wasm!`](crate::emit_sync_wasm)'s twin. This is the
/// harness the Durable Object's ingest store runs the family under.
#[macro_export]
macro_rules! emit_ingest_wasm {
    ($($name:ident),* $(,)?) => {
        $(
            #[::wasm_bindgen_test::wasm_bindgen_test]
            async fn $name() -> ::core::result::Result<(), $crate::Violation> {
                let __outcome =
                    $crate::__private::ingest_rules::$name(__ingest_fixture).await?;
                if let Some(__line) = __outcome.skip_line(::core::stringify!($name)) {
                    ::wasm_bindgen_test::console_log!("{}", __line);
                }
                Ok(())
            }
        )*
    };
}

/// Expands to a `[&str; N]` of the rule names, for the orphan meta-test.
///
/// Not an emitter and not promised; exported only because `macro_rules!` has no
/// other way to reach another crate's tests.
#[doc(hidden)]
#[macro_export]
macro_rules! __ingest_rule_names {
    ($($name:ident),* $(,)?) => { [ $( ::core::stringify!($name) ),* ] };
}

/// Every `pub async fn` declared at the top level of this file's
/// `ingest_rules` module: the same four-space prefix `cargo xtask spec-trace`
/// reads.
#[cfg(test)]
fn declared_rules() -> Vec<&'static str> {
    const SOURCE: &str = include_str!("ingest_suite.rs");
    const PREFIX: &str = "    pub async fn ";

    SOURCE
        .lines()
        .filter_map(|line| line.strip_prefix(PREFIX))
        .filter_map(|rest| {
            rest.split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
        })
        .collect()
}

/// No rule exists without appearing in the enumeration, and none is
/// enumerated without existing: `no_orphan_sync_rules`, one family over.
#[cfg(test)]
#[test]
fn no_orphan_ingest_rules() {
    let registered = crate::for_each_ingest_store_rule!(crate::__ingest_rule_names);
    let declared = declared_rules();

    assert!(
        !declared.is_empty(),
        "the source scan matched no rule at all"
    );
    let orphans: Vec<_> = declared
        .iter()
        .filter(|name| !registered.contains(*name))
        .collect();
    assert!(
        orphans.is_empty(),
        "these rules are absent from `for_each_ingest_store_rule!`, so no harness runs them: \
         {orphans:?}"
    );
    let missing: Vec<_> = registered
        .iter()
        .filter(|name| !declared.contains(*name))
        .collect();
    assert!(
        missing.is_empty(),
        "these rules are registered but not declared in `ingest_suite.rs`: {missing:?}"
    );
}

#[cfg(test)]
mod tests {
    use core::future::Future;

    use happenstance_testkit::{Capability, RuleOutcome, block_on};

    use super::{
        MAX_PROVOKED_TAGS, MAX_PROVOKED_TAGS_PER_BATCH, NO_EVENTS_PER_BATCH_LIMIT,
        NO_EVENTS_PER_BATCH_LIMIT_REASON, NO_PER_EVENT_LIMITS, NO_PER_EVENT_LIMITS_REASON,
        NO_TAGS_PER_BATCH_LIMIT, NO_TAGS_PER_BATCH_LIMIT_REASON,
        TAGS_PER_BATCH_PAST_THE_CALL_LENGTH_REASON, ingest_rules,
    };
    use crate::{
        IngestFixture, MAX_PROVOKED_BATCH_EVENTS, MemoryIngestFixture, MemoryIngestHandle,
    };

    /// The oracle, declaring a tag ceiling at the rule's cap and nothing else.
    struct TagsAtTheCap(MemoryIngestFixture);

    impl IngestFixture for TagsAtTheCap {
        type Store = MemoryIngestHandle;
        const MAX_TAGS_PER_EVENT: Option<usize> = Some(MAX_PROVOKED_TAGS);

        fn connect(&self) -> impl Future<Output = Self::Store> {
            self.0.connect()
        }
    }

    /// A ceiling the rule would have to allocate past its cap to exceed is
    /// not exercised (H-13), and a fixture with nothing else declared is a
    /// skip, not a pass. The oracle enforces no ceiling, so an exercised one
    /// would fail here.
    #[test]
    fn a_ceiling_at_the_cap_is_not_exercised() {
        let outcome = block_on(ingest_rules::ingest_validates_every_event_not_the_head(
            async || TagsAtTheCap(MemoryIngestFixture::new()),
        ));

        assert_eq!(
            outcome.map_err(|violation| violation.clause()),
            Ok(RuleOutcome::Skipped {
                capability: NO_PER_EVENT_LIMITS,
                reason: NO_PER_EVENT_LIMITS_REASON,
            })
        );
    }

    /// The tags-per-batch skip, as the rule reports it.
    const BATCH_SKIP: RuleOutcome = RuleOutcome::Skipped {
        capability: NO_TAGS_PER_BATCH_LIMIT,
        reason: NO_TAGS_PER_BATCH_LIMIT_REASON,
    };

    /// A fixture that declares no tags-per-batch ceiling is a skip, not a
    /// pass: the oracle enforces none, so a rule that ran would fail here.
    #[test]
    fn a_fixture_declaring_no_tags_per_batch_ceiling_is_a_skip() {
        let outcome = block_on(
            ingest_rules::ingest_holds_the_call_to_its_tags_per_batch_ceiling(async || {
                MemoryIngestFixture::new()
            }),
        );

        assert_eq!(
            outcome.map_err(|violation| violation.clause()),
            Ok(BATCH_SKIP)
        );
    }

    /// The oracle, declaring a tags-per-batch ceiling at the rule's cap and
    /// nothing else.
    struct BatchAtTheCap(MemoryIngestFixture);

    impl IngestFixture for BatchAtTheCap {
        type Store = MemoryIngestHandle;
        const MAX_TAGS_PER_BATCH: Option<usize> = Some(MAX_PROVOKED_TAGS_PER_BATCH);

        fn connect(&self) -> impl Future<Output = Self::Store> {
            self.0.connect()
        }
    }

    /// A tags-per-batch ceiling the rule would have to allocate past its cap
    /// to exceed is not exercised (H-13), and is reported as a skip.
    #[test]
    fn a_tags_per_batch_ceiling_at_the_cap_is_not_exercised() {
        let outcome = block_on(
            ingest_rules::ingest_holds_the_call_to_its_tags_per_batch_ceiling(async || {
                BatchAtTheCap(MemoryIngestFixture::new())
            }),
        );

        assert_eq!(
            outcome.map_err(|violation| violation.clause()),
            Ok(BATCH_SKIP)
        );
    }

    /// The oracle, declaring a tags-per-batch ceiling of `BATCH` and a
    /// per-event one of 8.
    struct Incoherent<const BATCH: usize>(MemoryIngestFixture);

    impl<const BATCH: usize> IngestFixture for Incoherent<BATCH> {
        type Store = MemoryIngestHandle;
        const MAX_TAGS_PER_EVENT: Option<usize> = Some(8);
        const MAX_TAGS_PER_BATCH: Option<usize> = Some(BATCH);

        fn connect(&self) -> impl Future<Output = Self::Store> {
            self.0.connect()
        }
    }

    /// A ceiling below the fixture's own per-event one is a violation before
    /// anything is written: a split never reaches a batch that lands.
    #[test]
    fn a_ceiling_below_the_per_event_one_is_a_violation() {
        let outcome = block_on(
            ingest_rules::ingest_holds_the_call_to_its_tags_per_batch_ceiling(async || {
                Incoherent::<4>(MemoryIngestFixture::new())
            }),
        );

        let violation = outcome.expect_err("a ceiling of 4 under 8 per event is incoherent");
        assert_eq!(violation.clause(), "VT-36");
        assert!(
            violation.message().contains("below its own ceiling of 8"),
            "{violation}"
        );
    }

    /// The oracle with removal declined in its own words.
    struct DeclinesRemoval(MemoryIngestFixture);

    /// What [`DeclinesRemoval`] says.
    const REMOVAL_DECLINED: &str = "a test fixture over the oracle that withholds its removal seam";

    impl IngestFixture for DeclinesRemoval {
        type Store = MemoryIngestHandle;
        const REMOVAL: Capability = Capability::declined(REMOVAL_DECLINED);

        fn connect(&self) -> impl Future<Output = Self::Store> {
            self.0.connect()
        }
    }

    /// A fixture that declines removal has SY-40's rule reported as a skip
    /// carrying its reason, not a pass and not a vanished test. The oracle's
    /// store could remove, so a rule that ran would pass here instead.
    #[test]
    fn a_fixture_declining_removal_is_a_skip_with_its_reason() {
        let outcome = block_on(ingest_rules::a_removed_event_is_not_readmitted(
            async || DeclinesRemoval(MemoryIngestFixture::new()),
        ));

        assert_eq!(
            outcome.map_err(|violation| violation.clause()),
            Ok(RuleOutcome::Skipped {
                capability: "REMOVAL",
                reason: REMOVAL_DECLINED,
            })
        );
    }

    /// The oracle granting removal runs SY-40's rule rather than skipping it.
    #[test]
    fn the_oracle_runs_the_removal_rule() {
        let outcome = block_on(ingest_rules::a_removed_event_is_not_readmitted(
            async || MemoryIngestFixture::new(),
        ));

        assert_eq!(
            outcome.map_err(|violation| violation.clause()),
            Ok(RuleOutcome::Ran)
        );
    }

    /// `usize::MAX` has no total past it, and is held to its declaration
    /// although it is far past the cap.
    #[test]
    fn a_ceiling_of_usize_max_is_a_violation() {
        let outcome = block_on(
            ingest_rules::ingest_holds_the_call_to_its_tags_per_batch_ceiling(async || {
                Incoherent::<{ usize::MAX }>(MemoryIngestFixture::new())
            }),
        );

        let violation = outcome.expect_err("usize::MAX is not a ceiling");
        assert_eq!(violation.clause(), "VT-36");
        assert!(violation.message().contains("usize::MAX"), "{violation}");
    }

    /// The events-per-call skip, as the rule reports it.
    const LENGTH_SKIP: RuleOutcome = RuleOutcome::Skipped {
        capability: NO_EVENTS_PER_BATCH_LIMIT,
        reason: NO_EVENTS_PER_BATCH_LIMIT_REASON,
    };

    /// The oracle, declaring an events-per-call ceiling of `EVENTS` and
    /// nothing else. The oracle enforces none, so an exercised ceiling fails.
    struct Length<const EVENTS: usize>(MemoryIngestFixture);

    impl<const EVENTS: usize> IngestFixture for Length<EVENTS> {
        type Store = MemoryIngestHandle;
        const MAX_EVENTS_PER_BATCH: Option<usize> = Some(EVENTS);

        fn connect(&self) -> impl Future<Output = Self::Store> {
            self.0.connect()
        }
    }

    /// A fixture that declares no events-per-call ceiling is a skip, not a
    /// pass: the oracle enforces none, so a rule that ran would fail here.
    #[test]
    fn a_fixture_declaring_no_events_per_batch_ceiling_is_a_skip() {
        let outcome = block_on(
            ingest_rules::ingest_holds_the_call_to_its_events_per_batch_ceiling(async || {
                MemoryIngestFixture::new()
            }),
        );

        assert_eq!(
            outcome.map_err(|violation| violation.clause()),
            Ok(LENGTH_SKIP)
        );
    }

    /// A ceiling the rule would have to allocate past its cap to exceed is
    /// not exercised (H-13), and is reported as a skip.
    #[test]
    fn an_events_per_batch_ceiling_at_the_cap_is_not_exercised() {
        let outcome = block_on(
            ingest_rules::ingest_holds_the_call_to_its_events_per_batch_ceiling(async || {
                Length::<MAX_PROVOKED_BATCH_EVENTS>(MemoryIngestFixture::new())
            }),
        );

        assert_eq!(
            outcome.map_err(|violation| violation.clause()),
            Ok(LENGTH_SKIP)
        );
    }

    /// An exercised ceiling the store does not enforce fails under VT-24:
    /// the oracle lands the over-ceiling call.
    #[test]
    fn an_unenforced_events_per_batch_ceiling_is_a_violation() {
        let outcome = block_on(
            ingest_rules::ingest_holds_the_call_to_its_events_per_batch_ceiling(async || {
                Length::<128>(MemoryIngestFixture::new())
            }),
        );

        let violation = outcome.expect_err("the oracle enforces no events-per-call ceiling");
        assert_eq!(violation.clause(), "VT-24");
        assert!(violation.message().contains("accepted"), "{violation}");
    }

    /// A ceiling too small to hold the control's two groups and its two
    /// compensation events is a violation before anything is written: it is
    /// far under VT-24's floor, and the rule cannot locate it.
    #[test]
    fn an_events_per_batch_ceiling_under_four_is_a_violation() {
        let outcome = block_on(
            ingest_rules::ingest_holds_the_call_to_its_events_per_batch_ceiling(async || {
                Length::<3>(MemoryIngestFixture::new())
            }),
        );

        let violation = outcome.expect_err("a ceiling of 3 events cannot be located");
        assert_eq!(violation.clause(), "VT-24");
        assert!(violation.message().contains("of 3 events"), "{violation}");
    }

    /// The oracle, declaring 64 tags per call, 8 per event and `EVENTS`
    /// events per call.
    struct TagsUnderLength<const EVENTS: usize>(MemoryIngestFixture);

    impl<const EVENTS: usize> IngestFixture for TagsUnderLength<EVENTS> {
        type Store = MemoryIngestHandle;
        const MAX_TAGS_PER_EVENT: Option<usize> = Some(8);
        const MAX_TAGS_PER_BATCH: Option<usize> = Some(64);
        const MAX_EVENTS_PER_BATCH: Option<usize> = Some(EVENTS);

        fn connect(&self) -> impl Future<Output = Self::Store> {
            self.0.connect()
        }
    }

    /// VT-36's reachable half: 65 tags at most 8 to an event need 9 events,
    /// past a ceiling of 7, so the tags ceiling cannot be crossed on its own.
    /// A violation before anything is written; the oracle would otherwise
    /// land the over call and fail the rule for a different reason.
    #[test]
    fn an_unreachable_tags_per_batch_ceiling_is_a_violation() {
        let outcome = block_on(
            ingest_rules::ingest_holds_the_call_to_its_tags_per_batch_ceiling(async || {
                TagsUnderLength::<7>(MemoryIngestFixture::new())
            }),
        );

        let violation = outcome.expect_err("65 tags do not fit in 7 events of 8");
        assert_eq!(violation.clause(), "VT-36");
        assert!(
            violation.message().contains("ceiling of 7 events"),
            "{violation}"
        );
    }

    /// Reachable, since 65 tags fit in 9 events of 8, but the rule's calls,
    /// one tag under the per-event ceiling and two compensation events, need
    /// more than 9: a skip with its own reason, not a violation of a coherent
    /// store and not a refusal under the wrong limit.
    #[test]
    fn a_reachable_tags_ceiling_the_rule_cannot_spread_under_is_a_skip() {
        let outcome = block_on(
            ingest_rules::ingest_holds_the_call_to_its_tags_per_batch_ceiling(async || {
                TagsUnderLength::<9>(MemoryIngestFixture::new())
            }),
        );

        assert_eq!(
            outcome.map_err(|violation| violation.clause()),
            Ok(RuleOutcome::Skipped {
                capability: NO_TAGS_PER_BATCH_LIMIT,
                reason: TAGS_PER_BATCH_PAST_THE_CALL_LENGTH_REASON,
            })
        );
    }
}
