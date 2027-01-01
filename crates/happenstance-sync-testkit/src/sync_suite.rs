//! The sync rules, their one enumeration, and the three emitters.
//!
//! Private: what a caller reaches is [`rules`], re-exported at the crate root,
//! and the macros, which `#[macro_export]` puts there regardless.

/// The `capability` SY-37's rule reports when the peer never showed it a
/// second page: the two declared limits that decide how much one pull carries.
///
/// Not a fixture constant, which is why it is spelled with its path: the
/// limits are the peer's own declaration, and they are what an adapter author
/// changes (or a fixture narrows) to let the rule see a page boundary.
pub const NO_SECOND_PAGE: &str = "PeerLimits::max_batch_events, PeerLimits::max_batch_bytes";

/// The reason SY-37's rule reports when the peer never showed it a second page.
///
/// Written by this crate rather than by the fixture, as
/// `happenstance_testkit::NO_CEILING_REASON` is, because it is the same
/// sentence for every peer that earns it. What the skip leaves unverified is
/// the whole of SY-37: the rule cannot fail a peer whose every answer fits in
/// one pull.
///
/// A peer that refused one of the rule's logs earns [`LOG_REFUSED`] instead,
/// because the fix is the opposite one: not narrower limits, but a push that
/// honours the limits already declared.
pub const NO_SECOND_PAGE_REASON: &str = "this peer showed no page boundary: one pull carried everything the rule \
     wrote, so a `Nothing` answered at a boundary could not be checked; narrow \
     the declared batch limits to let the rule see a page. SY-37 is unverified \
     for this peer";

/// The `capability` SY-37's rule reports when the peer showed no page boundary
/// and refused a push of one of its logs that its own declaration admits.
///
/// Distinct from [`NO_SECOND_PAGE`] because the two need opposite fixes: that
/// one asks for smaller limits, this one for a peer that takes what its limits
/// already say it takes. Which log was refused is in the reason:
/// [`COUNT_LOG_REFUSED_REASON`] or [`BYTE_LOG_REFUSED_REASON`].
pub const LOG_REFUSED: &str = "SyncPeer::push, within the peer's own PeerLimits";

/// The reason SY-37's rule reports when the peer refused its count-cut log.
///
/// That log pushes at most [`PeerLimits::max_batch_events`] events of at most
/// three payload bytes to a push, so a refusal is the peer stating batch
/// limits it does not impose. **SY-18's batch rule judges that:**
/// [`peer_takes_a_batch_at_its_declared_limits`] pushes `max_batch_events`
/// events at once, at least as many as any push of this log carries, since
/// [`MAX_PROVOKED_BATCH_EVENTS`] is above the log's 257, and fails a peer that
/// refuses them. This skip names the refusal for SY-37's own sake, and only
/// when the byte-cut log did not page: a byte-cut log that paged makes the
/// rule [`RuleOutcome::Ran`]. When both logs are refused this is the reason
/// given, because a refused byte-cut log fails `peer_declares_its_own_limits`
/// as well.
///
/// [`RuleOutcome::Ran`]: happenstance_testkit::RuleOutcome::Ran
/// [`peer_takes_a_batch_at_its_declared_limits`]: rules::peer_takes_a_batch_at_its_declared_limits
/// [`MAX_PROVOKED_BATCH_EVENTS`]: crate::MAX_PROVOKED_BATCH_EVENTS
///
/// [`PeerLimits::max_batch_events`]: happenstance_sync::PeerLimits::max_batch_events
pub const COUNT_LOG_REFUSED_REASON: &str = "this peer refused a push of the count-cut log, whose pushes carry at \
     most `max_batch_events` events of at most three bytes each: its declared \
     batch limits are not the limits it imposes, which SY-18's \
     `peer_takes_a_batch_at_its_declared_limits` judges, and the log showed no \
     page; SY-37 is unverified for this peer";

/// The reason SY-37's rule reports when the peer refused its byte-cut log, and
/// the count-cut log showed no page.
///
/// That log pushes one event to a push, its payload
/// [`PeerLimits::max_event_bytes`] capped by `max_batch_bytes`: no larger than
/// the boundary event `peer_declares_its_own_limits` pushes alone. So a
/// refusal is the peer taking smaller events than it declares, SY-18's
/// subject, and a peer that refuses it on size fails that rule too. Because
/// each push holds one event, a peer that overstates only `max_batch_bytes`
/// takes the log and pages it, which no rule could otherwise judge.
///
/// [`PeerLimits::max_event_bytes`]: happenstance_sync::PeerLimits::max_event_bytes
pub const BYTE_LOG_REFUSED_REASON: &str = "this peer refused a one-event push of the byte-cut log, whose events are \
     sized from its declared `max_event_bytes`: it takes smaller events than \
     it declares (SY-18's subject, judged by its rule), and the count-cut log \
     showed no page; SY-37 is unverified for this peer";

/// The `capability` SY-31's rule reports when the peer's
/// acknowledgement confirmed none of what the rule pushed.
///
/// Not a fixture constant, as [`NO_SECOND_PAGE`] is not: it names the field
/// whose value left the rule nothing to check.
pub const NO_CONFIRMATION: &str = "Ack::confirmed";

/// The reason SY-31's rule reports when the peer confirmed none of what it
/// pushed.
///
/// Written by this crate rather than by the fixture, because it is the same
/// sentence for every peer that earns it. Confirming nothing is safe, since a
/// spoke re-pushes and a re-delivery is a no-op, but it leaves the rule no
/// confirmation to hold to the log.
pub const NO_CONFIRMATION_REASON: &str = "this peer acknowledged the rule's push and confirmed none of the events \
     in it, so no confirmation could be held to what a fresh handle reads \
     back; confirming nothing is safe, because a spoke re-pushes and a \
     re-delivery is a no-op, but SY-31's durability half is unverified for \
     this peer";

/// The reason SY-41's rule reports when no oversized group reached the far
/// side: the store took neither shape, or both would pass this crate's caps
/// on what a rule builds.
///
/// Its `capability` is `"OVERSIZED_GROUP"`, the fixture's own constant, which
/// was declared supported and did not land a group.
pub const NO_OVERSIZED_GROUP_REASON: &str = "no group over this peer's declared limits could be put on the far side: \
     its store refused one of `max_batch_events` plus one events and one of \
     `max_batch_bytes` plus one bytes, or the declared limits are above what \
     a rule will build; SY-41 is unverified for this peer";

/// The sync rules. See the [crate documentation](crate) for what each covers.
///
/// Each rule is an async function taking `impl AsyncFn() -> F` — not a fixture
/// but how to make one, as in the event-store family — and returning
/// `Result<RuleOutcome, Violation>`.
///
/// # What no rule here does
///
/// **Decode a payload** (SY-35). Events are compared whole — identity, recorded
/// time and the opaque bytes — and never parsed. A suite that parsed `data`
/// would certify a peer that does, and ADR-0003's guarantee is that no peer
/// needs to.
///
/// **Hold two peers** (SY-8). Where a clause speaks of two peers, the rule plays
/// one of them itself: it is the side that pushes and pulls, and the fixture's
/// peer is the far side.
pub mod rules {
    use alloc::collections::BTreeMap;
    use alloc::format;
    use alloc::string::String;
    use alloc::vec;
    use alloc::vec::Vec;

    use happenstance_core::{
        AppendCondition, Event, EventId, EventType, MAX_EVENT_TYPE_LEN, MAX_TAG_LEN,
        MIN_SUPPORTED_EVENT_DATA_LEN, MIN_SUPPORTED_TAGS_PER_EVENT, Query, QueryItem, RecordedAt,
        SequencePosition, StoreId, Tag, Tags,
    };
    use happenstance_sync::{
        Ack, Classify, EventGroup, PeerLimits, PushBatch, ReplicatedEvent, SyncPeer, Waiting,
    };
    use happenstance_testkit::{Reopened, RuleOutcome};

    use crate::kv_capped::turnstile_seat_map;
    use crate::violation::{Violation, ensure};
    use crate::{Landed, MAX_PROVOKED_BATCH_BYTES, MAX_PROVOKED_BATCH_EVENTS, SyncFixture};

    mod condition_free;
    mod opaque;
    mod oversized;
    mod retention;
    mod whole_log;

    /// The most pulls a rule makes before it decides the peer will never say
    /// it has caught up. Far above what two or three tiny groups need under the
    /// minimum conformant limits; its job is to turn a peer that loops into a
    /// failure rather than a hang (H-13).
    const MAX_PULLS: usize = 64;

    /// The most groups past one that SY-37's rule writes to a peer in one log,
    /// whatever limits the peer declares (H-13). Twice the minimum conformant
    /// `max_batch_events`, so the reference peer pages more than once.
    const FILL_CAP: usize = 256;

    const SEAT_CLAIMED: EventType = EventType::from_static("SeatClaimed");
    const CLAIM_REVERSED: EventType = EventType::from_static("ClaimReversed");
    const READING_TAKEN: EventType = EventType::from_static("ReadingTaken");

    /// Two origins and an adjudicating hub, as raw store identities.
    const ORIGIN_A: StoreId = StoreId::from_bytes([0x11; 16]);
    const ORIGIN_B: StoreId = StoreId::from_bytes([0x22; 16]);
    const HUB: StoreId = StoreId::from_bytes([0x33; 16]);

    /// SY-18's three origins: the one that committed the seat map, and the two
    /// whose events sit at the declared boundary, in data and in metadata.
    const SEAT_MAP_ORIGIN: StoreId = StoreId::from_bytes([0x44; 16]);
    const BOUNDARY_ORIGIN: StoreId = StoreId::from_bytes([0x55; 16]);
    const METADATA_ORIGIN: StoreId = StoreId::from_bytes([0x66; 16]);

    /// SY-31's two origins, whose events the rule pushes in one batch.
    const DURABLE_ORIGIN: StoreId = StoreId::from_bytes([0x81; 16]);
    const DURABLE_TWIN: StoreId = StoreId::from_bytes([0x82; 16]);

    /// SY-16's origin, whose log the rule writes in two halves around a
    /// dropped handle.
    const RESUME_ORIGIN: StoreId = StoreId::from_bytes([0xB6; 16]);

    /// SY-23's three origins, in `EventId` order: the derive sorts a
    /// [`StoreId`] by its bytes.
    const ORDER_LOW: StoreId = StoreId::from_bytes([0xA1; 16]);
    const ORDER_MID: StoreId = StoreId::from_bytes([0xA2; 16]);
    const ORDER_HIGH: StoreId = StoreId::from_bytes([0xA3; 16]);

    /// The type of every event SY-18's batch rule pushes.
    const BATCH_FILLED: EventType = EventType::from_static("BatchFilled");

    /// SY-18's batch rule's two origins: the push at the declared event count
    /// with empty payloads, and the push at that count and the declared bytes.
    const COUNT_CORNER_ORIGIN: StoreId = StoreId::from_bytes([0x91; 16]);
    const BYTE_CORNER_ORIGIN: StoreId = StoreId::from_bytes([0x92; 16]);

    /// SY-30's origin, whose three groups the envelope rule pushes in one batch.
    const GROUPS_ORIGIN: StoreId = StoreId::from_bytes([0x93; 16]);
    /// The type of every event SY-30's rule pushes.
    const GROUP_WRITTEN: EventType = EventType::from_static("GroupWritten");
    /// The types SY-30's two guards name. Nothing the suite writes carries
    /// either, so a peer that evaluated the guards would find nothing to refuse
    /// and only SY-1's rule judges that mistake.
    const GUARDED_FIRST: EventType = EventType::from_static("GroupGuardedFirst");
    const GUARDED_LAST: EventType = EventType::from_static("GroupGuardedLast");

    /// SY-1: a peer appends every replicated event it does not already hold,
    /// and never evaluates an append condition — the origin's or its own — as a
    /// precondition.
    ///
    /// Two origins each claim the same seat under **byte-identical,
    /// position-free** guards: each decision was valid where it was made, and
    /// together they conflict. The rule pushes both, as the two origins would,
    /// and then pulls the peer's whole log. Both claims must be there.
    ///
    /// # Rejects
    ///
    /// A peer that evaluates the travelling guard against what it holds and
    /// refuses — or silently drops — the second claim. It is the natural first
    /// cut, because the guard arrives on the wire already, and it produces a
    /// peer set that never converges. `tests/wrong_peers.rs` carries both
    /// spellings: one that acknowledges the dropped claim as nothing appended,
    /// which the ack check catches, and one that acknowledges it as appended
    /// and drops it anyway, which only the pull of the whole log can see.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-1 if the peer refuses either push, reports either
    /// claim as anything but newly appended, or does not hand both back.
    pub async fn ingest_never_rejects<F: SyncFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "SY-1";
        let fixture = open().await;
        let peer = fixture.connect().await;
        let guard = seat_guard(CLAUSE)?;

        let mine = claim(ORIGIN_A, CLAUSE)?;
        let theirs = claim(ORIGIN_B, CLAUSE)?;
        for event in [&mine, &theirs] {
            let batch = PushBatch::new(vec![EventGroup::new(
                Some(guard.clone()),
                vec![event.clone()],
            )]);
            let ack = peer.push(&batch).await.map_err(|error| {
                Violation::new(
                    CLAUSE,
                    format!(
                        "the peer refused a replicated claim from {}: {error}",
                        event.id
                    ),
                )
            })?;
            ensure(ack.appended == 1 && ack.skipped == 0, CLAUSE, || {
                format!(
                    "the peer acknowledged the claim from {} as {} appended and {} skipped; \
                     it held nothing with that identity, so it must append it",
                    event.id, ack.appended, ack.skipped
                )
            })?;
        }

        let held: Vec<ReplicatedEvent> = pull_everything(&peer, CLAUSE)
            .await?
            .into_iter()
            .flat_map(|group| group.events)
            .collect();
        for expected in [&mine, &theirs] {
            ensure(held.contains(expected), CLAUSE, || {
                format!(
                    "the claim from {} is not in the peer's log, byte for byte; a conflicting \
                     claim already there is not a reason to drop it",
                    expected.id
                )
            })?;
        }
        Ok(RuleOutcome::Ran)
    }

    /// SY-2, the transport's half: a losing event and the compensation that
    /// answers it travel as one group, and a peer hands them back as one group.
    ///
    /// A hub has adjudicated a conflict: one claim won, and the other is sent on
    /// together with the reversal the hub wrote for it, in one
    /// [`EventGroup`]. Whoever pulls that from this peer ingests a group at a
    /// time, atomically (`IngestStore::ingest`), so a peer that splits the group
    /// hands its reader a log where the losing claim stands with nothing
    /// resolving it. The store-side half — one ingest commits the group whole —
    /// rides on ES-18 and on the ingest suite.
    ///
    /// # Rejects
    ///
    /// A peer that flattens what it is pushed into one group per event, or
    /// that pages by event count and ends a pull between the two.
    /// `tests/wrong_peers.rs` carries both.
    ///
    /// # Does not reject
    ///
    /// **Compensate-after-commit**, the defect SY-2's own `Rejects` paragraph
    /// names: ingest the losing event, return, and author the compensation
    /// afterwards. That is the authoring side's mistake, made before anything
    /// reaches a peer, and a rule that holds only a peer cannot see it — this
    /// rule hands the peer a group that is already whole. The authoring half is
    /// tracked by #320; until it lands, a green run here certifies the
    /// transport and nothing upstream of it.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-2 if the peer refuses the pushes, or if the group
    /// it hands back with the losing claim does not also hold its reversal.
    pub async fn compensation_is_atomic_with_the_losing_event<F: SyncFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "SY-2";
        let fixture = open().await;
        let peer = fixture.connect().await;

        let winner = claim(ORIGIN_A, CLAUSE)?;
        let losing = claim(ORIGIN_B, CLAUSE)?;
        let reversal = replicated(HUB, CLAIM_REVERSED, CLAUSE)?;
        let batch = PushBatch::new(vec![
            EventGroup::new(None, vec![winner]),
            EventGroup::new(None, vec![losing.clone(), reversal.clone()]),
        ]);
        peer.push(&batch).await.map_err(|error| {
            Violation::new(
                CLAUSE,
                format!("the peer refused a batch well inside the minimum limits: {error}"),
            )
        })?;

        let groups = pull_everything(&peer, CLAUSE).await?;
        let Some(carrying) = groups.iter().find(|group| group.events.contains(&losing)) else {
            return Err(Violation::new(
                CLAUSE,
                format!("the losing claim {} never came back", losing.id),
            ));
        };
        ensure(carrying.events.contains(&reversal), CLAUSE, || {
            format!(
                "the losing claim {} came back in a group without its reversal {}; a reader \
                 ingesting that group commits the claim with nothing resolving it",
                losing.id, reversal.id
            )
        })?;
        Ok(RuleOutcome::Ran)
    }

    /// SY-18: a peer declares the limits it imposes, synchronously, and the
    /// declaration is true: an event it admits lands, so a runner that read it
    /// learns of an event that cannot land *before* pushing, not at ingest.
    ///
    /// The rule plays that runner. It reads [`SyncPeer::limits`] before it
    /// pushes anything, and then:
    ///
    /// 1. reads it again, because a declaration that changes between two reads
    ///    cannot be relied on before a push;
    /// 2. holds `max_event_bytes` to VT-21's floor,
    ///    [`MIN_SUPPORTED_EVENT_DATA_LEN`]. Every peer the suite is mounted on
    ///    passes this line, which is where the floor is compared across the
    ///    peer set;
    /// 3. runs the Turnstile experiment: a 340,000-byte seat map, already
    ///    committed at its origin. If the declaration admits it, it is pushed
    ///    and must land. If not, the runner parks it without a round trip,
    ///    which is the prevention, and nothing is pushed;
    /// 4. pushes two events at the declaration's own boundary and at the
    ///    contract's envelope floors at once: `max_event_bytes` of opaque bytes
    ///    (capped by `max_batch_bytes`), carried once in data and once in
    ///    metadata, because the declaration bounds the two together; a type of
    ///    [`MAX_EVENT_TYPE_LEN`] bytes; and [`MIN_SUPPORTED_TAGS_PER_EVENT`]
    ///    tags of [`MAX_TAG_LEN`] bytes each. The declaration must admit each,
    ///    and each must land, acknowledged as appended. A limit on the envelope
    ///    or on metadata that the peer imposes without declaring it is a limit
    ///    discovered at ingest;
    /// 5. pulls the whole log back: every event that landed is held, byte for
    ///    byte, which rejects a peer that accepts and truncates.
    ///
    /// The asynchronous form of the declaration, which SY-18 also rejects,
    /// cannot be written: `limits` is not `async` on the port, so the compiler
    /// is that check and no mutant is needed for it.
    ///
    /// A peer that declares more than [`MAX_PROVOKED_BATCH_BYTES`] has its
    /// boundary tested at that ceiling rather than at its declaration, because
    /// the event is allocated whole (H-13). The rule still runs.
    ///
    /// # Rejects
    ///
    /// `tests/wrong_limits.rs` carries eight mistakes over the KV-capped
    /// reference peer, one for each check above:
    ///
    /// * declarations rewritten over unchanged behaviour: no value cap, which
    ///   admits the seat map that ingest then parks; the raw 131,072-byte value
    ///   cap, as if a value held the payload alone, which admits a boundary
    ///   event ingest refuses; a byte below VT-21's floor; a declaration that
    ///   changes between two reads; and `max_batch_events` of zero, which
    ///   admits no event at all;
    /// * behaviour changed under an honest declaration: a cap of 1,024 bytes on
    ///   metadata, Workers KV's, that the declaration does not state; data
    ///   truncated on a large push and acknowledged as appended; and a large
    ///   event stored whole and acknowledged as skipped.
    ///
    /// # Does not reject
    ///
    /// A runner that ignores `limits()`. That is the runner's defect, and #244
    /// owns it; a peer can only make its declaration true. Nor limits that go
    /// stale between the read and the push: [`PeerLimits::admits`] is advisory,
    /// and what keeps that survivable is the `Park` and `Split` classes SY-36
    /// checks.
    ///
    /// Nor a lie about `max_batch_bytes` or `max_batch_events` alone. This rule
    /// holds the limits a peer imposes on *an event*, and reads the batch
    /// limits only to size the boundary event. A batch at them that is refused
    /// is [`peer_takes_a_batch_at_its_declared_limits`]'s to judge, and a
    /// batch over them is SY-36's `Split`, not a fact that can never land.
    ///
    /// [`PeerLimits::admits`]: happenstance_sync::PeerLimits::admits
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-18 if the declaration changes between two reads,
    /// declares below VT-21's floor, or admits no event at its own boundary;
    /// or if an event the declaration admits is refused, acknowledged as
    /// anything but one appended, or not handed back whole. The floor breach
    /// cites VT-21 in its message.
    pub async fn peer_declares_its_own_limits<F: SyncFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "SY-18";
        let fixture = open().await;
        let peer = fixture.connect().await;

        let limits = peer.limits();
        let again = peer.limits();
        ensure(again == limits, CLAUSE, || {
            format!(
                "the peer declared {limits:?} and then {again:?}; a declaration that changes \
                 between two reads cannot be relied on before a push"
            )
        })?;
        ensure(
            limits.max_event_bytes >= MIN_SUPPORTED_EVENT_DATA_LEN,
            CLAUSE,
            || {
                format!(
                    "the peer declares max_event_bytes of {}, below VT-21's floor of \
                     {MIN_SUPPORTED_EVENT_DATA_LEN}",
                    limits.max_event_bytes
                )
            },
        )?;

        let mut landed = Vec::new();
        let seat_map = one_event(turnstile_seat_map(SEAT_MAP_ORIGIN, CLAUSE)?);
        if limits.admits(&seat_map) {
            push_admitted(&peer, &seat_map, "the 340,000-byte seat map", CLAUSE).await?;
            landed.push(seat_map);
        }

        let size = limits
            .max_event_bytes
            .min(limits.max_batch_bytes)
            .min(MAX_PROVOKED_BATCH_BYTES);
        for carrier in [Carrier::Data, Carrier::Metadata] {
            let boundary = one_event(event_at_the_envelope_floors(size, carrier, CLAUSE)?);
            ensure(limits.admits(&boundary), CLAUSE, || {
                format!(
                    "the declaration {limits:?} admits no event of {size} bytes in its \
                     {carrier:?}, the size it states it accepts"
                )
            })?;
            push_admitted(&peer, &boundary, carrier.describe(), CLAUSE).await?;
            landed.push(boundary);
        }

        let held: Vec<ReplicatedEvent> = pull_everything(&peer, CLAUSE)
            .await?
            .into_iter()
            .flat_map(|group| group.events)
            .collect();
        for expected in landed.iter().flat_map(PushBatch::events) {
            ensure(held.contains(expected), CLAUSE, || {
                format!(
                    "event {} of {} bytes was acknowledged and is not in the peer's log, \
                     byte for byte",
                    expected.id,
                    expected.payload_len()
                )
            })?;
        }
        Ok(RuleOutcome::Ran)
    }

    /// SY-36: every error a peer reports states its failure class, and the
    /// class is the one its adapter says it is.
    ///
    /// The fixture drives a fresh handle into every refusal it can produce and
    /// declares each one's class ([`SyncFixture::refusals`]); the rule checks
    /// that each provocation was refused, and that the error's
    /// [`Classify::class`] answers what was declared. The class is read twice
    /// from the same value, because SY-36 makes it a function of the error
    /// alone.
    ///
    /// # Rejects
    ///
    /// A peer that reports every failure as one class — the opaque error
    /// ADR-0026 rejected, with a trait impl bolted on so it compiles.
    /// `tests/wrong_peers.rs` carries it, as `Transient` for everything, which
    /// retries a batch that can only ever be split.
    ///
    /// The rule's other three refusals each have a mutant there too: a fixture
    /// that declares no refusal, a peer that accepts the push its fixture says
    /// it refuses, and an error whose class changes between two reads.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-36 if the fixture declares no refusal, if a
    /// provocation succeeds, or if a refusal's class is not the declared one or
    /// changes between two reads.
    pub async fn every_refusal_states_its_class<F: SyncFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "SY-36";
        let fixture = open().await;
        let peer = fixture.connect().await;

        let refusals = fixture.refusals(&peer).await?;
        ensure(!refusals.is_empty(), CLAUSE, || {
            String::from(
                "the fixture declared no refusal; every peer can be refused something, and a \
                 rule checked against nothing has checked nothing",
            )
        })?;
        for refusal in refusals {
            let Err(error) = refusal.outcome else {
                return Err(Violation::new(
                    CLAUSE,
                    format!(
                        "the peer accepted {}, which its fixture says it refuses",
                        refusal.provoked_by
                    ),
                ));
            };
            let (first, second) = (error.class(), error.class());
            ensure(first == second, CLAUSE, || {
                format!(
                    "the refusal of {} answered {first:?} and then {second:?}; the class must \
                     be a function of the error alone",
                    refusal.provoked_by
                )
            })?;
            ensure(first == refusal.declared, CLAUSE, || {
                format!(
                    "the refusal of {} ({error}) states {first:?}, and its fixture declares \
                     {:?}",
                    refusal.provoked_by, refusal.declared
                )
            })?;
        }
        Ok(RuleOutcome::Ran)
    }

    /// SY-33: a peer refuses a push for transport or authorisation reasons
    /// only, never for a condition-level one, so no refusal's answer varies
    /// with what the receiver holds.
    ///
    /// The fixture drives the peer into every refusal it can produce
    /// ([`SyncFixture::refusals`]) twice, on one handle: once on the fresh
    /// receiver, and once after the rule has grown its log. In between, the
    /// rule pushes a probe, a claim under the position-free guard "nobody has
    /// claimed the slot", then a seed of a rival claim on that slot and
    /// unrelated notes, then the probe again and the probe's shape from a
    /// fresh origin. Every provocation, and each probe, must be answered the
    /// same both times: accepted, or refused with the same
    /// [`FailureClass`](happenstance_sync::FailureClass).
    ///
    /// Only refusals are compared. What an acknowledgement counts is SY-1's
    /// and SY-31's to judge, so a peer that drops the rival claim and says so
    /// in its ack fails `ingest_never_rejects` and passes this rule.
    ///
    /// # SY-38's refusal is not counted
    ///
    /// The one log-dependent refusal SY-33 permits is SY-38's, of an event
    /// claiming the receiver's own identity that it does not hold (ADR-0098).
    /// The rule never provokes it: its three origins are fixed identities of
    /// its own, which no fixture in this workspace gives its receiver and a
    /// store that mints its identity at random does not draw, so no push it
    /// makes is an own-identity claim. A fixture that declares an own-identity claim
    /// among its refusals is answered the same both times, because a refused
    /// claim writes nothing and no push can make the receiver hold its own
    /// identity: the claim is as unheld after the seed as before it.
    ///
    /// # Rejects
    ///
    /// A peer that refuses what it holds, as a "duplicate"; one that refuses,
    /// with an error, a group whose guard its log violates, as a "conflict",
    /// which SY-1's rule rejects too; and one whose oversized-push refusal is
    /// `Split` on an empty log and `Stop` once it holds anything, which SY-36's
    /// rule, on a fresh peer, cannot see. `tests/wrong_refusals.rs` carries
    /// all three.
    ///
    /// # Does not reject
    ///
    /// A refusal keyed on log contents the rule's seed does not produce, such
    /// as a count past some threshold. The rule can vary only the state it can
    /// write through the port, and the seed is the state a condition-level
    /// refusal reads: a held identity and an event the travelling guard names.
    /// Nor does it tell a log-keyed refusal from a fixture whose provocation
    /// depends on something its first run spent, such as a quota: that reads
    /// as condition-derived here, and no fixture in this workspace has one.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-33 if the peer refuses the seed, if a probe or a
    /// provocation is answered differently once the receiver holds the seed,
    /// or if the fixture provokes different refusals the second time.
    pub async fn refusal_is_never_condition_derived<F: SyncFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        let fixture = open().await;
        let peer = fixture.connect().await;
        condition_free::never_condition_derived(&fixture, &peer).await?;
        Ok(RuleOutcome::Ran)
    }

    /// SY-37: a peer that answers a pull with [`Waiting::Nothing`] hands back
    /// an empty batch on the next pull from the token that answer carried.
    ///
    /// The rule writes two logs, each to a fresh peer from `open`:
    ///
    /// 1. **Cut by count**: 257 single-event groups of a few bytes, pushed at
    ///    most [`PeerLimits::max_batch_events`] to a push, so a peer that pages
    ///    at any event count up to 256 shows a page boundary.
    /// 2. **Cut by bytes**: single-event groups whose payloads are sized from
    ///    the declared limits so [`PeerLimits::max_batch_bytes`] ends a page
    ///    before the event count does, one group past that page, pushed one
    ///    event to a push so the pull alone draws the boundary. Written only
    ///    where the bytes do cut first, and the log fits in 257 groups and
    ///    64 MiB.
    ///
    /// On each it follows the peer's tokens from the start, and on the first
    /// `Nothing` pulls once more from that token. That pull must be empty. A
    /// peer that never says `Nothing` passes: it costs its runner the empty
    /// pull, and never a missed event.
    ///
    /// A log the peer refuses to take is not built, and shows no page. Whose
    /// failure the refusal is depends on the log. The byte-cut log goes one
    /// event to a push, each sized from [`PeerLimits::max_event_bytes`] and no
    /// larger than SY-18's boundary event, so refusing it is SY-18's subject,
    /// and `peer_declares_its_own_limits` judges it; a peer that overstates
    /// only `max_batch_bytes` takes it. The count-cut log is tiny events, at
    /// most `max_batch_events` to a push, so refusing it is a lie about the
    /// batch limits, which that rule says it does not judge and
    /// [`peer_takes_a_batch_at_its_declared_limits`] judges.
    ///
    /// If neither log showed a second non-empty page, the rule could not have
    /// failed the peer, and it reports a skip rather than a pass: naming
    /// [`LOG_REFUSED`] if the peer refused a log, with
    /// [`COUNT_LOG_REFUSED_REASON`] or [`BYTE_LOG_REFUSED_REASON`] saying which
    /// (the count-cut one if both), and [`NO_SECOND_PAGE`] if it took every log
    /// the rule wrote and one pull carried each. The two need opposite fixes: a
    /// push that honours the declared limits, and narrower limits. One log that
    /// paged is enough for the rule to have run, so a refusal of the other is
    /// not reported over it.
    ///
    /// The bound on pulls — one more than the log has groups — is the suite's
    /// liveness guard, not SY-37's claim: a peer that ignores its token and
    /// keeps handing back groups is reported here, and fails SY-1's and SY-2's
    /// rules too.
    ///
    /// [`NO_SECOND_PAGE`]: crate::NO_SECOND_PAGE
    /// [`LOG_REFUSED`]: crate::LOG_REFUSED
    /// [`COUNT_LOG_REFUSED_REASON`]: crate::COUNT_LOG_REFUSED_REASON
    /// [`BYTE_LOG_REFUSED_REASON`]: crate::BYTE_LOG_REFUSED_REASON
    ///
    /// # Rejects
    ///
    /// A peer that says `Nothing` because its page ran out rather than its log
    /// — the natural slip for an adapter that reports "this page is the last
    /// one I fetched" — so a runner that believes it stops short and the rest
    /// of the log waits for the next wake. `tests/wrong_peers.rs` carries two:
    /// a peer that says `Nothing` on every pull, which the count-cut log
    /// catches, and one that says it whenever a page carried fewer events than
    /// `max_batch_events`, which only the byte-cut log can catch.
    ///
    /// # Does not reject
    ///
    /// A wrong [`Waiting::Events`] count: it is advisory, and checking it would
    /// need a snapshot of the far side the port does not offer. Nor a peer
    /// that says `Nothing` while stalled behind a group too large for any pull:
    /// a conformant push cannot put such a group on the far side, and
    /// [`a_pull_never_stalls_behind_an_oversized_group`] lands one through the
    /// fixture and judges it (SY-41). Nor a peer whose single
    /// pull carries all of both logs, which it reports as a skip; the caps
    /// bound the work against a peer that declares huge limits (H-13), at that
    /// price.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-37 if the peer refuses a pull, keeps handing back
    /// groups past the log the rule wrote, or hands back events on the pull
    /// after it said nothing was waiting.
    pub async fn nothing_waiting_means_the_next_pull_is_empty<F: SyncFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "SY-37";

        let by_count = {
            let fixture = open().await;
            let peer = fixture.connect().await;
            write_log(&peer, Fill::cut_by_count(&peer.limits()), CLAUSE).await?
        };

        let fixture = open().await;
        let peer = fixture.connect().await;
        let by_bytes = match Fill::cut_by_bytes(&peer.limits()) {
            Some(fill) => write_log(&peer, fill, CLAUSE).await?,
            // Not written: the count cuts first, or the log would pass a cap.
            None => Log::NoPage,
        };

        Ok(match (by_count, by_bytes) {
            (Log::Paged, _) | (_, Log::Paged) => RuleOutcome::Ran,
            // The count-cut refusal first: it is the batch-limit lie, which
            // SY-18's batch rule judges, while its per-event rule reports the
            // byte-cut one.
            (Log::Refused, _) => RuleOutcome::Skipped {
                capability: crate::LOG_REFUSED,
                reason: crate::COUNT_LOG_REFUSED_REASON,
            },
            (Log::NoPage, Log::Refused) => RuleOutcome::Skipped {
                capability: crate::LOG_REFUSED,
                reason: crate::BYTE_LOG_REFUSED_REASON,
            },
            (Log::NoPage, Log::NoPage) => RuleOutcome::Skipped {
                capability: crate::NO_SECOND_PAGE,
                reason: crate::NO_SECOND_PAGE_REASON,
            },
        })
    }

    /// SY-31: an [`Ack`] confirms only what the far side still holds once the
    /// handle that acknowledged is gone.
    ///
    /// SY-31's confirmation watermark is advanced to [`Ack::confirmed`], "what
    /// the far side has now durably seen", and SY-24's forwarding never offers
    /// anything at or below it again. So a confirmation sent before the write
    /// is durable loses that write for good: the spoke's watermark has passed
    /// it, and nothing re-sends it.
    ///
    /// The rule pushes one batch of two groups from two origins, at origin
    /// positions 3 and 7 and 2, drops the handle that pushed, reopens the
    /// fixture when it can, connects a fresh handle onto it and pulls
    /// everything. Then every pushed event at or below the confirmed mark for
    /// its origin is held, byte for byte, and every confirmed mark names an
    /// event the fresh handle holds. `confirmed` is read as a high-water mark,
    /// never as everything up to: no position below a mark that the rule did
    /// not push is assumed held.
    ///
    /// "Not durable" is observed as "gone once the acking handle is dropped",
    /// and, when the fixture declares [`SyncFixture::REOPEN`], as "gone once
    /// the fixture is reopened", the process crash CF-17 lets a fixture stage.
    /// The reopen must answer [`Reopened::Discarded`]; a fixture that declares
    /// the capability and keeps the provided `reopen` is a violation here. A
    /// fixture that declines it is run as before, and a peer that buffers in
    /// memory every handle shares, and would lose it to a crash, passes: that
    /// is what the declension costs, and its reason is the fixture's to state.
    ///
    /// [`Reopened::Discarded`]: happenstance_testkit::Reopened::Discarded
    ///
    /// A peer whose ack confirms none of the pushed events has given the rule
    /// nothing to check, so the rule reports
    /// [`Skipped`](RuleOutcome::Skipped) with
    /// [`NO_CONFIRMATION`](crate::NO_CONFIRMATION) rather than a pass.
    ///
    /// [`Ack`]: happenstance_sync::Ack
    /// [`Ack::confirmed`]: happenstance_sync::Ack::confirmed
    ///
    /// # Rejects
    ///
    /// A write-behind cache that acknowledges a push on admission and commits
    /// it later, so a handle dropped in between has confirmed what the peer
    /// never held. `tests/wrong_peers.rs` carries it, and the peer that
    /// confirms nothing, which this rule must skip. `tests/wrong_reopens.rs`
    /// carries the same cache in memory every handle shares, which only a
    /// reopen can show.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-31 if the peer refuses the push or a pull, if a
    /// fixture declaring [`SyncFixture::REOPEN`] reopened nothing, if a
    /// confirmed event is not held by a fresh handle, or if a confirmed mark
    /// names no event the fresh handle holds.
    pub async fn ack_never_confirms_a_non_durable_event<F: SyncFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "SY-31";
        let fixture = open().await;
        let first = durable_reading(DURABLE_ORIGIN, 3, b"sy31-p-3", CLAUSE)?;
        let second = durable_reading(DURABLE_ORIGIN, 7, b"sy31-p-7", CLAUSE)?;
        let other = durable_reading(DURABLE_TWIN, 2, b"sy31-q-2", CLAUSE)?;
        let batch = PushBatch::new(vec![
            EventGroup::new(None, vec![first, second]),
            EventGroup::new(None, vec![other]),
        ]);

        let ack = {
            let peer = fixture.connect().await;
            peer.push(&batch).await.map_err(|error| {
                Violation::new(
                    CLAUSE,
                    format!("the peer refused a batch well inside the minimum limits: {error}"),
                )
            })?
            // The acking handle is dropped here: what it confirmed must
            // outlive it.
        };
        if F::REOPEN.is_supported() {
            ensure(
                fixture.reopen().await == Reopened::Discarded,
                CLAUSE,
                || {
                    String::from(
                        "the fixture declares REOPEN supported and its reopen answered \
                         `Nothing`: `SyncFixture::reopen` is not overridden, or its override \
                         reopened nothing, so the crash this rule stages never happened",
                    )
                },
            )?;
        }

        let fresh = fixture.connect().await;
        let held: Vec<ReplicatedEvent> = pull_everything(&fresh, CLAUSE)
            .await?
            .into_iter()
            .flat_map(|group| group.events)
            .collect();
        let covered: Vec<&ReplicatedEvent> = batch
            .events()
            .filter(|event| {
                ack.confirmed
                    .get(event.id.store())
                    .is_some_and(|confirmed| event.id.position() <= confirmed)
            })
            .collect();
        if covered.is_empty() {
            return Ok(RuleOutcome::Skipped {
                capability: crate::NO_CONFIRMATION,
                reason: crate::NO_CONFIRMATION_REASON,
            });
        }
        for event in covered {
            ensure(held.contains(event), CLAUSE, || {
                format!(
                    "the peer confirmed {} and a fresh handle onto it does not hold it, byte for \
                     byte; a spoke's watermark passes it, so it is never pushed again",
                    event.id
                )
            })?;
        }
        // The high-water reading: each mark names a position the peer holds,
        // and nothing is inferred about the positions below it.
        for (origin, position) in ack.confirmed.iter() {
            let id = EventId::new(origin, position);
            ensure(held.iter().any(|event| event.id == id), CLAUSE, || {
                format!(
                    "the peer confirmed {id} as the highest position it holds from {origin}, \
                     and a fresh handle onto it holds no event with that identity"
                )
            })?;
        }
        Ok(RuleOutcome::Ran)
    }

    /// SY-18: a peer's declared batch limits are the limits it imposes: a push
    /// at the declared corner, which the declaration admits, lands whole.
    ///
    /// [`peer_declares_its_own_limits`] holds the declaration to one event at a
    /// time. This rule holds its other half, [`PeerLimits::max_batch_events`]
    /// and [`PeerLimits::max_batch_bytes`], to a push as large as they say. A
    /// runner that honours them and is refused anyway has been told a limit
    /// that is not the one imposed, and learns the real one at ingest. The
    /// rule plays that runner. It reads [`SyncPeer::limits`] once, and then:
    ///
    /// 1. takes the corner's event count, `max_batch_events` capped by
    ///    [`MAX_PROVOKED_BATCH_EVENTS`], and its bytes, `max_batch_bytes`
    ///    capped by [`MAX_PROVOKED_BATCH_BYTES`] and by what that many events
    ///    can carry with none over `max_event_bytes`;
    /// 2. pushes the **count corner**: that many single-event groups with
    ///    empty payloads. The declaration must admit it, and it must land,
    ///    every event acknowledged as appended;
    /// 3. pushes the **full corner**, when it has any bytes: as many
    ///    single-event groups again, from a second origin, whose payloads
    ///    total exactly the corner's bytes and differ by at most one byte. The
    ///    same must hold;
    /// 4. pulls the whole log back: every event of both pushes is held, byte
    ///    for byte, which rejects a peer that acknowledges what it dropped.
    ///
    /// Two pushes rather than one, so a refusal names the limit that was not
    /// imposed: the count corner carries no bytes. And the events are as small
    /// as the corner allows, with no guard, tags or metadata, so a lie about a
    /// per-event limit, which is [`peer_declares_its_own_limits`]'s to judge,
    /// cannot fail this rule as well.
    ///
    /// [`PeerLimits::max_batch_events`]: happenstance_sync::PeerLimits::max_batch_events
    /// [`PeerLimits::max_batch_bytes`]: happenstance_sync::PeerLimits::max_batch_bytes
    /// [`MAX_PROVOKED_BATCH_EVENTS`]: crate::MAX_PROVOKED_BATCH_EVENTS
    /// [`MAX_PROVOKED_BATCH_BYTES`]: crate::MAX_PROVOKED_BATCH_BYTES
    ///
    /// # Rejects
    ///
    /// `tests/wrong_peers.rs` carries five, each over the reference peer:
    /// a peer that takes fewer events to a push than it declares, and one that
    /// declares twice the `max_batch_bytes` it enforces, which SY-37's rule
    /// also uses to attribute its skips; two that refuse *at* the declared
    /// limit, `>=` where the declaration means `>`, one on the event count and
    /// one on the bytes, which pin each corner to the declaration exactly; and
    /// a peer that stores only the head of a large push and acknowledges all
    /// of it, which only the pull-back sees.
    ///
    /// # Does not reject
    ///
    /// A peer that *accepts* more than it declares: a runner that reads the
    /// declaration never sends more, so nothing is lost. Nor the refusal of a
    /// push one byte over the declaration, which is SY-36's `Split` and
    /// [`every_refusal_states_its_class`]'s to judge. Nor a pull larger than
    /// the declaration: the batch limits bind a push. Nor a declaration of
    /// `max_batch_events` of zero, which [`peer_declares_its_own_limits`]
    /// fails and this rule has no corner to push into, so it pushes nothing
    /// and runs. Nor a peer whose limits are true up to the caps and false
    /// above them, because the corner is built at the caps.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-18 if the declaration does not admit one of the
    /// corners, if the peer refuses either push or acknowledges it as anything
    /// but every event appended, or if an event of either is not handed back
    /// whole; or if the peer refuses a pull or keeps handing back groups past
    /// one pull per event pushed.
    pub async fn peer_takes_a_batch_at_its_declared_limits<F: SyncFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "SY-18";
        let fixture = open().await;
        let peer = fixture.connect().await;

        let limits = peer.limits();
        let events = limits.max_batch_events.min(MAX_PROVOKED_BATCH_EVENTS);
        if events == 0 {
            // A declaration that admits no event: `peer_declares_its_own_limits`
            // fails it, and there is no corner here to push into.
            return Ok(RuleOutcome::Ran);
        }

        // The most bytes `events` events carry with none over `max_event_bytes`.
        let bytes = limits
            .max_batch_bytes
            .min(MAX_PROVOKED_BATCH_BYTES)
            .min(events.saturating_mul(limits.max_event_bytes));

        let mut landed =
            vec![push_the_corner(&peer, &limits, COUNT_CORNER_ORIGIN, events, 0, CLAUSE).await?];
        if bytes > 0 {
            landed.push(
                push_the_corner(&peer, &limits, BYTE_CORNER_ORIGIN, events, bytes, CLAUSE).await?,
            );
        }

        // One pull per event pushed, and the empty one that ends the log: a
        // peer that pages one event at a time still fits (H-13).
        let pushed = landed
            .iter()
            .map(|batch| batch.events().count())
            .sum::<usize>();
        let held: BTreeMap<EventId, ReplicatedEvent> =
            pull_up_to(&peer, pushed.saturating_add(1), CLAUSE)
                .await?
                .into_iter()
                .flat_map(|group| group.events)
                .map(|event| (event.id, event))
                .collect();
        for expected in landed.iter().flat_map(PushBatch::events) {
            ensure(held.get(&expected.id) == Some(expected), CLAUSE, || {
                format!(
                    "event {} of {} bytes, in a push at the declared batch limits, was \
                     acknowledged and is not in the peer's log, byte for byte",
                    expected.id,
                    expected.payload_len()
                )
            })?;
        }
        Ok(RuleOutcome::Ran)
    }

    /// SY-30: the decomposition into independently conditioned groups is kept
    /// end to end. What a peer is pushed as three groups it hands back as
    /// those three groups: the same boundaries, the same events in order, and
    /// the same guards.
    ///
    /// One push of `[a1, a2]` under a guard, `[b1]` under none, and `[c1, c2]`
    /// under a second guard, all from one origin, well inside the minimum
    /// limits; then a pull of the whole log. Both guards are position-free, so
    /// SY-6's refusal of a guard carrying `after` never reaches them, and they
    /// name types nothing in the suite writes, so a peer that evaluated them
    /// would refuse nothing here.
    ///
    /// A peer that relays is what makes this the transport's obligation and not
    /// only the envelope's: a hub that forwards a spoke's group merged with its
    /// neighbours, or without its guard, publishes a decomposition the origin
    /// never made, and the next hop can no longer tell which events were
    /// decided together, or under what (SY-39 is the store's half).
    ///
    /// # Rejects
    ///
    /// The page-as-one-group peer #420 replaced, which hands a pull back as one
    /// unguarded group, and a peer that keeps every boundary and drops the
    /// guard. `tests/wrong_peers.rs` carries both, and SY-2's two mutants, the
    /// flattener and the peer that pages by event, fail this rule too.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-30 if the peer refuses the push or a pull, or hands
    /// back anything but the groups it was pushed.
    pub async fn push_envelope_preserves_group_boundaries<F: SyncFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "SY-30";
        let fixture = open().await;
        let peer = fixture.connect().await;

        let first = guard_on(GUARDED_FIRST, CLAUSE)?;
        let last = guard_on(GUARDED_LAST, CLAUSE)?;
        let pushed = vec![
            EventGroup::new(Some(first), vec![grouped(1, CLAUSE)?, grouped(2, CLAUSE)?]),
            EventGroup::new(None, vec![grouped(3, CLAUSE)?]),
            EventGroup::new(Some(last), vec![grouped(4, CLAUSE)?, grouped(5, CLAUSE)?]),
        ];
        let batch = PushBatch::new(pushed);
        peer.push(&batch).await.map_err(|error| {
            Violation::new(
                CLAUSE,
                format!("the peer refused three groups well inside the minimum limits: {error}"),
            )
        })?;

        let held = pull_everything(&peer, CLAUSE).await?;
        let shape = |groups: &[EventGroup]| -> Vec<(usize, bool)> {
            groups
                .iter()
                .map(|group| (group.events.len(), group.guard.is_some()))
                .collect()
        };
        ensure(held == batch.groups, CLAUSE, || {
            format!(
                "the peer was pushed groups of (events, guarded) {:?} and handed back {:?}; a \
                 reader of that log cannot tell which events were decided together, or under \
                 what",
                shape(&batch.groups),
                shape(&held)
            )
        })?;
        Ok(RuleOutcome::Ran)
    }

    /// SY-28, and SY-27 beneath it: a round trip preserves the whole log. Once
    /// the two sides have pushed and pulled to quiescence, each holds the same
    /// set of `EventId`s, each event with byte-identical type, tags, data and
    /// metadata, and the recorded time it was pushed with (VT-9).
    ///
    /// The rule plays one side (SY-8). It pushes a log spread over both axes
    /// a filter on `Query`'s surface cuts along, types and tags — two origins,
    /// three event types, two regions, a confidential pricing slice in a
    /// two-event group, an untagged event and one with metadata — pulls from
    /// the start until the peer hands back an empty batch, and holds what came
    /// back to what went: every identity, every byte. It compares no position
    /// (SY-19): an identity is the origin's, compared whole, and the origin
    /// positions leave gaps, as a conformant origin may.
    ///
    /// # Rejects
    ///
    /// A peer that replicates a slice: one that withholds from its
    /// counterpart the events a type or tag filter matches, among the types
    /// and tags the rule's own log carries — the scoped hub or filtered spoke
    /// ADR-0027 kept off the 1.0 port. It stores and acknowledges every
    /// push truthfully, so no other rule sees it. `tests/wrong_scopes.rs`
    /// carries it with three filters, by tag, by type, and by type and tag.
    ///
    /// # Does not reject
    ///
    /// An identity the rule never pushed: on a far side that holds more, the
    /// rule's side would hold it too once it had pulled, and the two sets would
    /// still agree. Nor a peer that hands an event back twice, byte-identical:
    /// redelivery is SY-11's, and the model family judges it. Nor a filter that
    /// matches none of the rule's events, such as one on a tag its log never
    /// carries: the rule sees only what it pushed.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-28 if the peer refuses the push or a pull, keeps
    /// handing back groups past the suite's pull bound, withholds a pushed
    /// event, hands one back changed, or hands one identity back as two
    /// different events.
    pub async fn round_trip_preserves_the_whole_log<F: SyncFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "SY-28";
        let fixture = open().await;
        let peer = fixture.connect().await;
        let log = whole_log::sliced_log(CLAUSE)?;
        peer.push(&log).await.map_err(|error| {
            Violation::new(
                CLAUSE,
                format!("the peer refused a batch well inside the minimum limits: {error}"),
            )
        })?;
        let handed_back = pull_everything(&peer, CLAUSE).await?;
        whole_log::holds_the_whole_log(
            &log,
            handed_back.into_iter().flat_map(|group| group.events),
            CLAUSE,
        )?;
        Ok(RuleOutcome::Ran)
    }

    /// SY-35: what replication reasons about is in the tags, so a peer has no
    /// use for an event's `data` or `metadata` and carries both unread.
    ///
    /// The rule pushes one event whose data no codec can read and one whose
    /// metadata none can, pulls them back, and compares whole events. Every
    /// other peer rule's payload is readable text, so this one alone sees a
    /// peer that reads them.
    ///
    /// # Rejects
    ///
    /// A peer that keeps payloads as text, in a JSON string or a text column:
    /// it replaces what is not UTF-8 on the way in, acknowledges the push, and
    /// hands back different bytes. `tests/wrong_peers.rs` carries it, and
    /// asserts that every other rule passes it. A peer that refuses the push
    /// because it could not decode it fails too.
    ///
    /// # Does not reject
    ///
    /// A peer that decodes a payload where it can and stores the bytes it was
    /// given: nothing it hands back shows it looked.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-35 if the peer refuses the push or a pull,
    /// withholds either event, or hands one back changed.
    pub async fn undecodable_bytes_survive_the_peer<F: SyncFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "SY-35";
        let fixture = open().await;
        let peer = fixture.connect().await;
        let log = opaque::undecodable_log(CLAUSE)?;
        peer.push(&log).await.map_err(|error| {
            Violation::new(
                CLAUSE,
                format!(
                    "the peer refused two small events whose bytes no codec reads; a peer never \
                     decodes a payload: {error}"
                ),
            )
        })?;
        let handed_back = pull_everything(&peer, CLAUSE).await?;
        whole_log::holds_the_whole_log(
            &log,
            handed_back.into_iter().flat_map(|group| group.events),
            CLAUSE,
        )?;
        Ok(RuleOutcome::Ran)
    }

    /// SY-16: resume state is an owned value the caller supplies, not a
    /// handle the peer holds, so a resume token outlives the handle that
    /// issued it.
    ///
    /// The rule pushes the first half of an origin's log through one handle,
    /// pulls to the end and keeps the last token, and **drops the handle**.
    /// Then it connects a new handle, pushes the second half through it, and
    /// pulls
    /// from the kept token to the end. What comes back must be exactly the
    /// second half: no event of the first half again, and none of the second
    /// missing. Events are compared whole, never decoded (SY-35).
    ///
    /// # Rejects
    ///
    /// A peer whose cursor lives in the handle: it answers a token by reading
    /// on from where *this handle* last stopped, which is right for as long as
    /// one handle lives, and on a new handle starts again from the beginning.
    /// A runner that reconnects after a dropped connection is handed the whole
    /// log again. `tests/wrong_peers.rs` carries it, and asserts that every
    /// other rule passes it.
    ///
    /// # Does not reject
    ///
    /// A peer that re-delivers an event the token already passed, byte for
    /// byte, on the *same* handle: redelivery is SY-11's, and the model family
    /// judges it. Nor a token lost to a crash: the rule drops a handle, not
    /// the medium, and a reopen is SY-31's rule to stage, so a fixture that
    /// declares `REOPEN` and reopens nothing fails that rule and not this one.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-16 if the peer refuses a push or a pull, or if the
    /// pull from the kept token on the new handle hands back an event of the
    /// first half or misses one of the second.
    pub async fn resume_survives_a_dropped_peer_handle<F: SyncFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "SY-16";
        let fixture = open().await;
        // Three single-event groups from `start`, every other origin position:
        // gapped, as a conformant origin may leave them. These are positions
        // the origin chose to send, never a claim about what the peer assigns.
        let half = |start: u64| -> Result<PushBatch, Violation> {
            let groups = (0..3)
                .map(|step| start + 2 * step)
                .map(|position| {
                    let data = format!("sy16-{position}");
                    durable_reading(RESUME_ORIGIN, position, data.as_bytes(), CLAUSE)
                        .map(|event| EventGroup::new(None, vec![event]))
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(PushBatch::new(groups))
        };
        let first = half(1)?;
        let second = half(11)?;

        let token = {
            let peer = fixture.connect().await;
            peer.push(&first).await.map_err(|error| {
                Violation::new(
                    CLAUSE,
                    format!("the peer refused a batch well inside the minimum limits: {error}"),
                )
            })?;
            let (_, token) = pull_from(&peer, None, CLAUSE).await?;
            token.ok_or_else(|| {
                Violation::new(
                    CLAUSE,
                    "the peer took a push and a pull from the start handed back nothing, so \
                     there is no token to resume from",
                )
            })?
            // The issuing handle is dropped here: the token must outlive it.
        };

        let peer = fixture.connect().await;
        peer.push(&second).await.map_err(|error| {
            Violation::new(
                CLAUSE,
                format!("the peer refused a batch well inside the minimum limits: {error}"),
            )
        })?;
        let (resumed, _) = pull_from(&peer, Some(token), CLAUSE).await?;
        let handed_back: Vec<ReplicatedEvent> =
            resumed.into_iter().flat_map(|group| group.events).collect();
        for event in first.events() {
            ensure(!handed_back.contains(event), CLAUSE, || {
                format!(
                    "a new handle resumed from a token the dropped one issued after {} and handed \
                     it back again: the peer kept its place in the handle, not in the token",
                    event.id
                )
            })?;
        }
        for event in second.events() {
            ensure(handed_back.contains(event), CLAUSE, || {
                format!(
                    "a new handle resumed from a token the dropped one issued, and did not hand \
                     back {}, written after the token, byte for byte",
                    event.id
                )
            })?;
        }
        Ok(RuleOutcome::Ran)
    }

    /// SY-32: a peer that has forgotten history reports the floor, and
    /// refuses a resume token below it with class
    /// [`Reseed`](happenstance_sync::FailureClass::Reseed), so a peer that was
    /// offline longer than its retention window is told it cannot converge
    /// rather than converging on a strict subset in silence.
    ///
    /// The rule plays the vessel (SY-8). A shore origin's log is pushed one
    /// group per day, on a test clock: days 0 and 10, then a pull to the end
    /// whose token is the vessel that goes offline on day 10; days 20, 50 and
    /// 70, then a pull from that token to the end whose token is a vessel that
    /// last synced on day 70; then days 100 and 125. On day 130 the fixture
    /// compacts on a 90-day window, forgetting days 0 to 20. Then:
    ///
    /// * the peer's [`retention_floor`](happenstance_sync::PeerLimits::retention_floor)
    ///   names one of the events it was asked to forget;
    /// * a pull from the day-10 token is refused with class `Reseed`;
    /// * so is a pull from the start: a peer that has compacted cannot hand a
    ///   strict subset to an edge that lost its token, or to a runner that
    ///   drops its token on a stop;
    /// * a pull from the day-70 token hands back exactly the events of days 100
    ///   and 125, compared whole (SY-35), each once.
    ///
    /// A fixture that declines [`COMPACTION`](crate::SyncFixture::COMPACTION)
    /// is reported [`Skipped`](RuleOutcome::Skipped) with its stated reason.
    ///
    /// # Rejects
    ///
    /// A peer that compacts and answers the stale token anyway: one that
    /// drains its log without an offset, so the old index lands on a later
    /// group, and one that declares a floor and answers a stale token from
    /// it, and one that serves a pull from the start from its floor. Each
    /// converges on a strict subset in silence. Also a peer that refuses and
    /// declares no floor or its oldest retained event as one, one that refuses
    /// as `Transient`, which a runner retries for ever, and one that refuses
    /// every token once compacted. `tests/wrong_retention.rs` carries all seven.
    ///
    /// # Does not reject
    ///
    /// A floor naming the wrong forgotten event: any event the rule asked the
    /// peer to forget passes, and the reference peer's unit tests pin which
    /// one. Nor a scattered purge, which SY-32 does not report in 1.x.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-32 if the peer refuses a push or a resumable
    /// pull, declares no floor or a floor it was not asked to forget, answers
    /// the stale token or a pull from the start, refuses either with a class
    /// other than `Reseed`, or hands
    /// back anything but the events written after the recent token.
    pub async fn retention_gap_is_reported_not_silent<F: SyncFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        let fixture = open().await;
        if let Some(reason) = F::COMPACTION.reason() {
            return Ok(RuleOutcome::Skipped {
                capability: "COMPACTION",
                reason,
            });
        }
        let peer = fixture.connect().await;
        retention::reported_not_silent(&fixture, &peer).await?;
        Ok(RuleOutcome::Ran)
    }

    /// SY-41: a write group over the peer's declared limits is sent whole and
    /// alone, or refused loudly, and never holds every later pull empty.
    ///
    /// The group is an ordinary append on the far side's own store, whose
    /// ceilings are not the peer's: a push cannot carry it there, so the
    /// fixture lands it ([`land_oversized`](crate::SyncFixture::land_oversized))
    /// between two one-event groups pushed as usual. Twice, each on a fresh
    /// fixture, for the two limits that cut a page:
    ///
    /// * one more event than `max_batch_events`, one byte each;
    /// * one more byte than `max_batch_bytes`, in events no larger than
    ///   `max_event_bytes`.
    ///
    /// The rule then follows the peer's tokens. Every pull must hand back a
    /// batch that is not empty until all three groups have arrived, each whole
    /// and once, and the batch carrying the oversized group must carry nothing
    /// else. A refusal passes in place of the oversized group if its class is
    /// anything but `Transient`: it stops the edge where someone can see it.
    ///
    /// A shape the store itself refuses is not judged, because no such append
    /// can exist there. Neither is one above
    /// [`MAX_PROVOKED_BATCH_EVENTS`] or [`MAX_PROVOKED_BATCH_BYTES`]. If
    /// neither shape lands, or the fixture declines
    /// [`OVERSIZED_GROUP`](crate::SyncFixture::OVERSIZED_GROUP), the rule is
    /// [`Skipped`](RuleOutcome::Skipped).
    ///
    /// # Rejects
    ///
    /// A peer that hands back an empty batch and the token it was given when
    /// the group at the head of its page does not fit: every pull after that
    /// answers `Ok` and carries nothing, and the edge reports itself healthy
    /// (#565). Also a peer that steps over the group, one that splits it, one
    /// that lets another group ride with it, and one that refuses it as
    /// `Transient`, which a runner retries for ever.
    /// `tests/wrong_oversized.rs` carries all five.
    ///
    /// # Does not reject
    ///
    /// A page over the declared limits made only of groups within them. Nor a
    /// loud refusal that does not say which group it stopped at.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-41 if the peer refuses a one-event push, answers
    /// a pull with an empty batch while a group it holds is still to come,
    /// sends another group beside the oversized one, hands back a group it
    /// was not given, or refuses the pull as `Transient` or with no oversized
    /// group left. Whatever the fixture reports if it cannot land the group.
    pub async fn a_pull_never_stalls_behind_an_oversized_group<F: SyncFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CAPABILITY: &str = "OVERSIZED_GROUP";

        if let Some(reason) = F::OVERSIZED_GROUP.reason() {
            return Ok(RuleOutcome::Skipped {
                capability: CAPABILITY,
                reason,
            });
        }
        let by_events = oversized::never_stalls(&open().await, oversized::Over::Events).await?;
        let by_bytes = oversized::never_stalls(&open().await, oversized::Over::Bytes).await?;
        if by_events == Landed::RefusedByStore && by_bytes == Landed::RefusedByStore {
            return Ok(RuleOutcome::Skipped {
                capability: CAPABILITY,
                reason: super::NO_OVERSIZED_GROUP_REASON,
            });
        }
        Ok(RuleOutcome::Ran)
    }

    /// What one log SY-37's rule wrote showed it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Log {
        /// Built, and a second non-empty page was seen: a `Nothing` at a
        /// boundary could have been a lie, and was checked.
        Paged,
        /// Built, or not written at all, and no page boundary was seen.
        NoPage,
        /// The peer refused a push of it, so it was not built.
        Refused,
    }

    /// Whether the peer took every push of a log.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Pushed {
        All,
        Refused,
    }

    /// Writes `fill` to `peer` and, if the peer took it, follows its tokens.
    async fn write_log<P: SyncPeer>(
        peer: &P,
        fill: Fill,
        clause: &'static str,
    ) -> Result<Log, Violation> {
        Ok(match fill_with_readings(peer, fill, clause).await? {
            Pushed::Refused => Log::Refused,
            Pushed::All if follow_tokens(peer, fill.groups, clause).await? => Log::Paged,
            Pushed::All => Log::NoPage,
        })
    }

    /// One log SY-37's rule writes: how many single-event groups, how many
    /// payload bytes each carries at least, and how many groups go in a push.
    #[derive(Debug, Clone, Copy)]
    struct Fill {
        groups: usize,
        payload: usize,
        per_push: usize,
    }

    impl Fill {
        /// The cap plus one groups with tiny payloads, whatever the peer
        /// declares: a peer that pages at any count up to the cap shows a
        /// second page, including one whose declaration understates it.
        fn cut_by_count(limits: &PeerLimits) -> Self {
            Self {
                groups: FILL_CAP.saturating_add(1),
                payload: 0,
                per_push: limits.max_batch_events.max(1),
            }
        }

        /// One group more than `max_batch_bytes` admits at the largest payload
        /// the peer takes, when that is fewer events than `max_batch_events`;
        /// `None` when the count cuts first or the log would pass either cap.
        ///
        /// Pushed one event at a time. The page boundary is the pull's to
        /// draw, and a push of one event no larger than SY-18's boundary event
        /// can be refused only for a per-event limit, which SY-18's rule
        /// judges. A push of a full page would also be refused by a peer that
        /// overstates `max_batch_bytes` alone, which is SY-18's batch rule's
        /// to judge, not this log's.
        fn cut_by_bytes(limits: &PeerLimits) -> Option<Self> {
            let payload = limits.max_event_bytes.min(limits.max_batch_bytes);
            let per_page = limits.max_batch_bytes.checked_div(payload)?;
            let groups = per_page.checked_add(1)?;
            let bytes = groups.checked_mul(payload)?;
            let fits = per_page < limits.max_batch_events
                && groups <= FILL_CAP.saturating_add(1)
                && bytes <= MAX_PROVOKED_BATCH_BYTES;
            fits.then_some(Self {
                groups,
                payload,
                per_push: 1,
            })
        }
    }

    /// Follows `peer`'s tokens from the start of a log of `groups` groups, and
    /// checks the pull after the first `Nothing`. Answers whether a second
    /// non-empty page was seen, which is when a `Nothing` could have been a
    /// lie about a page boundary.
    async fn follow_tokens<P: SyncPeer>(
        peer: &P,
        groups: usize,
        clause: &'static str,
    ) -> Result<bool, Violation> {
        let refused = |error| Violation::new(clause, format!("the peer refused a pull: {error}"));
        let mut resume = None;
        let mut pages = 0_usize;
        // The suite's liveness guard: a log of `groups` groups cannot fill more
        // non-empty pulls than that unless the peer repeats itself; one more for
        // the pull that ends it.
        for _ in 0..=groups {
            let pulled = peer.pull(resume.as_ref()).await.map_err(refused)?;
            if !pulled.batch.groups.is_empty() {
                pages = pages.saturating_add(1);
            }
            match pulled.waiting {
                Waiting::Nothing => {
                    let next = peer.pull(Some(&pulled.resume)).await.map_err(refused)?;
                    let missed = next.batch.events().count();
                    ensure(missed == 0, clause, || {
                        format!(
                            "the peer said nothing was waiting, and the next pull from the token \
                             it returned carried {missed} event(s); a runner that believed it \
                             stopped short of them"
                        )
                    })?;
                    return Ok(pages >= 2);
                }
                Waiting::Unknown | Waiting::Events(_) if pulled.batch.groups.is_empty() => {
                    return Ok(pages >= 2);
                }
                Waiting::Unknown | Waiting::Events(_) => resume = Some(pulled.resume),
            }
        }
        Err(Violation::new(
            clause,
            format!(
                "the peer was still handing back groups of a {groups}-group log after {} pulls",
                groups.saturating_add(1)
            ),
        ))
    }

    /// SY-23: the order a deployment may rely on peer-independently,
    /// [`EventId`] order, is the same on this peer as on every other, whatever
    /// order the events arrived in.
    ///
    /// The rule plays the other peer, which holds the events as their origins
    /// wrote them. Three origins number their events with gaps, which the
    /// contract allows, and the rule pushes them one to a push in an arrival
    /// order unlike their `EventId` order, in which an origin's higher position
    /// arrives before its lower one, as a delayed page lands after a later one.
    /// It then pulls the peer's whole log, sorts it by `EventId` and compares
    /// it with its own copy, sorted the same way, event by event and byte for
    /// byte. Nothing is decoded (SY-35), and the rule never asks the peer for
    /// an order: where it hands events back in arrival order, SY-25's subject,
    /// the sort makes that irrelevant.
    ///
    /// # Rejects
    ///
    /// A peer that dedupes by the highest origin position it has seen from
    /// each origin rather than by identity: the cheap shortcut its own
    /// [`Ack::confirmed`] watermark invites. It drops an origin's lower event
    /// when it arrives after a higher one, so its `EventId` order is missing
    /// an event every other peer's has, and a deployment sorting by it
    /// produces different output there. `tests/wrong_orders.rs` carries it,
    /// beside its faithful control.
    ///
    /// # Does not reject
    ///
    /// An `Ord` on [`EventId`] other than `(origin, origin_position)`, sorted
    /// with the origin first, which is the other half of SY-23. That order is
    /// `happenstance-core`'s derive (`identity.rs`, VT-5), and no peer can
    /// supply its own. The rule sorts with it, so a change there would move
    /// the order on every peer together, which this rule cannot see.
    ///
    /// # Errors
    ///
    /// A [`Violation`] of SY-23 if the peer refuses a push or a pull, or if
    /// its log, sorted by `EventId`, is not the pushed events sorted the same
    /// way.
    pub async fn event_id_order_is_identical_on_every_peer<F: SyncFixture>(
        open: impl AsyncFn() -> F,
    ) -> Result<RuleOutcome, Violation> {
        const CLAUSE: &str = "SY-23";
        let fixture = open().await;
        let peer = fixture.connect().await;
        let arriving = arrival_order(CLAUSE)?;
        for event in &arriving {
            peer.push(&one_event(event.clone()))
                .await
                .map_err(|error| {
                    Violation::new(
                        CLAUSE,
                        format!("the peer refused a one-event push of {}: {error}", event.id),
                    )
                })?;
        }

        let mut held: Vec<ReplicatedEvent> = pull_everything(&peer, CLAUSE)
            .await?
            .into_iter()
            .flat_map(|group| group.events)
            .collect();
        held.sort_by_key(|event| event.id);
        let mut origins = arriving;
        origins.sort_by_key(|event| event.id);
        let ids = |events: &[ReplicatedEvent]| -> Vec<EventId> {
            events.iter().map(|event| event.id).collect()
        };
        ensure(ids(&held) == ids(&origins), CLAUSE, || {
            format!(
                "sorted by EventId, the peer holds {:?} and its origins wrote {:?}; a \
                 deployment that sorts by EventId gets different output on this peer",
                ids(&held),
                ids(&origins)
            )
        })?;
        for (kept, written) in held.iter().zip(&origins) {
            ensure(kept == written, CLAUSE, || {
                format!(
                    "{} is held with a recorded time or bytes other than its origin's; sorted \
                     by EventId, the two logs agree on identities and not on content",
                    kept.id
                )
            })?;
        }
        Ok(RuleOutcome::Ran)
    }

    /// Pushes `fill.groups` single-event groups from [`ORIGIN_A`], at most
    /// `fill.per_push` to a push. Answers whether the peer took them all.
    async fn fill_with_readings<P: SyncPeer>(
        peer: &P,
        fill: Fill,
        clause: &'static str,
    ) -> Result<Pushed, Violation> {
        let Fill {
            groups: count,
            payload,
            per_push: chunk,
        } = fill;
        let mut position = SequencePosition::FIRST;
        let mut groups = Vec::with_capacity(chunk.min(count));
        for reading in 1..=count {
            // Distinct opaque bytes per event, padded to the fill's payload
            // size, and never parsed (SY-35).
            let mut data = reading.to_string().into_bytes();
            data.resize(data.len().max(payload), 0);
            let event = Event::new(READING_TAKEN, data).map_err(|error| {
                Violation::new(clause, format!("the rule's own event is invalid: {error}"))
            })?;
            groups.push(EventGroup::new(
                None,
                vec![ReplicatedEvent::new(
                    EventId::new(ORIGIN_A, position),
                    RecordedAt::from_millis(1_800_000_000_000),
                    event,
                )],
            ));
            position = position
                .next()
                .ok_or_else(|| Violation::new(clause, "the rule's log ran out of positions"))?;

            if groups.len() == chunk || reading == count {
                let batch = PushBatch::new(core::mem::take(&mut groups));
                // A refusal here is the peer disagreeing with its own
                // declaration. Whose failure that is depends on the log: for
                // the byte-cut log, one event sized from `max_event_bytes` to a
                // push, it is SY-18's per-event rule's to judge; for the
                // count-cut log, tiny events at most `max_batch_events` to a
                // push, it is a lie about batch limits, SY-18's batch rule's
                // to judge. The caller reports which, as a skip, unless the
                // other log paged.
                if peer.push(&batch).await.is_err() {
                    return Ok(Pushed::Refused);
                }
            }
        }
        Ok(Pushed::All)
    }

    /// Pulls from the start of the peer's log until it hands back an empty
    /// batch, which the port defines as caught up.
    ///
    /// It ignores [`Pulled::waiting`](happenstance_sync::Pulled::waiting) on
    /// purpose, so a peer wrong about it fails SY-37's rule and only that one.
    async fn pull_everything<P: SyncPeer>(
        peer: &P,
        clause: &'static str,
    ) -> Result<Vec<EventGroup>, Violation> {
        pull_up_to(peer, MAX_PULLS, clause).await
    }

    /// Pulls from `from` until the peer hands back an empty batch, and answers
    /// what came back with the last token a non-empty pull issued.
    async fn pull_from<P: SyncPeer>(
        peer: &P,
        from: Option<P::Resume>,
        clause: &'static str,
    ) -> Result<(Vec<EventGroup>, Option<P::Resume>), Violation> {
        let mut groups = Vec::new();
        let mut resume = from;
        for _ in 0..MAX_PULLS {
            let pulled = peer.pull(resume.as_ref()).await.map_err(|error| {
                Violation::new(clause, format!("the peer refused a pull: {error}"))
            })?;
            if pulled.batch.groups.is_empty() {
                return Ok((groups, resume));
            }
            groups.extend(pulled.batch.groups);
            resume = Some(pulled.resume);
        }
        Err(Violation::new(
            clause,
            format!("the peer was still handing back groups after {MAX_PULLS} pulls"),
        ))
    }

    /// [`pull_everything`], giving up after `max_pulls` pulls rather than
    /// [`MAX_PULLS`]: for a rule whose log is too long for that bound.
    async fn pull_up_to<P: SyncPeer>(
        peer: &P,
        max_pulls: usize,
        clause: &'static str,
    ) -> Result<Vec<EventGroup>, Violation> {
        let mut groups = Vec::new();
        let mut resume: Option<P::Resume> = None;
        for _ in 0..max_pulls {
            let pulled = peer.pull(resume.as_ref()).await.map_err(|error| {
                Violation::new(clause, format!("the peer refused a pull: {error}"))
            })?;
            if pulled.batch.groups.is_empty() {
                return Ok(groups);
            }
            groups.extend(pulled.batch.groups);
            resume = Some(pulled.resume);
        }
        Err(Violation::new(
            clause,
            format!("the peer was still handing back groups after {max_pulls} pulls"),
        ))
    }

    /// SY-23's log, in the order it arrives: three origins, each numbering
    /// its events with gaps, interleaved unlike their `EventId` order, and the
    /// low origin's and the high origin's higher position each arriving before
    /// its lower one. The positions are what the origins chose to send, never
    /// a claim about what a peer assigns.
    fn arrival_order(clause: &'static str) -> Result<Vec<ReplicatedEvent>, Violation> {
        [
            (ORDER_LOW, 5),
            (ORDER_MID, 3),
            (ORDER_HIGH, 4),
            (ORDER_LOW, 2),
            (ORDER_HIGH, 1),
            (ORDER_MID, 8),
        ]
        .into_iter()
        .map(|(origin, position)| {
            let data = format!("sy23 {origin} {position}");
            durable_reading(origin, position, data.as_bytes(), clause)
        })
        .collect()
    }

    /// `event` as a batch of one group.
    fn one_event(event: ReplicatedEvent) -> PushBatch {
        PushBatch::new(vec![EventGroup::new(None, vec![event])])
    }

    /// Pushes `batch`, which the peer's declaration admits, and requires it to
    /// land as one event appended. A refusal here is the failure SY-18 exists
    /// to move: found at ingest, after the origin committed.
    async fn push_admitted<P: SyncPeer>(
        peer: &P,
        batch: &PushBatch,
        what: &str,
        clause: &'static str,
    ) -> Result<(), Violation> {
        let ack = push_or_report(
            peer,
            batch,
            what,
            "the failure was relocated to ingest, not prevented",
            clause,
        )
        .await?;
        ensure(ack.appended == 1 && ack.skipped == 0, clause, || {
            format!(
                "the peer acknowledged {what} as {} appended and {} skipped; it held nothing \
                 with that identity, so it must append it",
                ack.appended, ack.skipped
            )
        })
    }

    /// Pushes `batch`, which the peer's declaration admits, and reports a
    /// refusal as `what` refused, followed by `meaning`: what the refusal says
    /// about the peer.
    async fn push_or_report<P: SyncPeer>(
        peer: &P,
        batch: &PushBatch,
        what: &str,
        meaning: &str,
        clause: &'static str,
    ) -> Result<Ack, Violation> {
        peer.push(batch).await.map_err(|error| {
            Violation::new(
                clause,
                format!(
                    "the declared limits admit {what} and the push refused it ({error}, class \
                     {:?}): {meaning}",
                    error.class()
                ),
            )
        })
    }

    /// Builds the batch at a corner of `limits` — `events` single-event
    /// groups carrying `bytes` payload bytes between them — checks that the
    /// declaration admits it, and pushes it: it must land whole, every event
    /// acknowledged as appended. Answers the batch, for the pull-back.
    async fn push_the_corner<P: SyncPeer>(
        peer: &P,
        limits: &PeerLimits,
        origin: StoreId,
        events: usize,
        bytes: usize,
        clause: &'static str,
    ) -> Result<PushBatch, Violation> {
        let batch = batch_at_the_corner(origin, events, bytes, clause)?;
        let what = format!("a push of {events} events and {bytes} payload bytes");
        ensure(limits.admits(&batch), clause, || {
            format!(
                "the declaration {limits:?} does not admit {what}, a batch at the limits \
                 it states"
            )
        })?;
        let ack = push_or_report(
            peer,
            &batch,
            &what,
            "a declared batch limit this peer does not impose",
            clause,
        )
        .await?;
        let expected = u64::try_from(events).map_err(|error| {
            Violation::new(
                clause,
                format!("the rule's own event count is too large: {error}"),
            )
        })?;
        ensure(ack.appended == expected && ack.skipped == 0, clause, || {
            format!(
                "the peer acknowledged {what} as {} appended and {} skipped; it held none of \
                 those identities, so it must append all {expected}",
                ack.appended, ack.skipped
            )
        })?;
        Ok(batch)
    }

    /// `events` single-event groups from `origin`, at its positions from the
    /// first, whose payloads total exactly `bytes`: each `bytes / events`
    /// long, and the first `bytes % events` one byte longer. The bytes are
    /// zeros and are never parsed (SY-35).
    ///
    /// Single-event groups with no guard, no tags and no metadata, so a peer
    /// has nothing to cut, evaluate or cap but the batch itself.
    fn batch_at_the_corner(
        origin: StoreId,
        events: usize,
        bytes: usize,
        clause: &'static str,
    ) -> Result<PushBatch, Violation> {
        let no_events = || Violation::new(clause, "the rule built a corner of no events");
        let base = bytes.checked_div(events).ok_or_else(no_events)?;
        let longer = bytes.checked_rem(events).ok_or_else(no_events)?;

        let mut position = SequencePosition::FIRST;
        let mut groups = Vec::with_capacity(events);
        for index in 0..events {
            let size = if index < longer {
                base.saturating_add(1)
            } else {
                base
            };
            let event = Event::new(BATCH_FILLED, vec![0_u8; size]).map_err(|error| {
                Violation::new(clause, format!("the rule's own event is invalid: {error}"))
            })?;
            groups.push(EventGroup::new(
                None,
                vec![ReplicatedEvent::new(
                    EventId::new(origin, position),
                    RecordedAt::from_millis(1_800_000_000_000),
                    event,
                )],
            ));
            position = position
                .next()
                .ok_or_else(|| Violation::new(clause, "the rule's corner ran out of positions"))?;
        }
        Ok(PushBatch::new(groups))
    }

    /// Which of an event's two opaque fields carries a boundary event's bytes.
    ///
    /// Both, one event each, because `max_event_bytes` bounds
    /// [`ReplicatedEvent::payload_len`], which is data and metadata together:
    /// a peer that stores metadata somewhere smaller has a limit its
    /// declaration does not state.
    #[derive(Debug, Clone, Copy)]
    enum Carrier {
        Data,
        Metadata,
    }

    impl Carrier {
        /// What the violation message calls the event this carrier builds.
        const fn describe(self) -> &'static str {
            match self {
                Self::Data => "an event at the declared boundary, in its data",
                Self::Metadata => "an event at the declared boundary, in its metadata",
            }
        }

        /// Each boundary event's origin, so the two are distinct facts.
        const fn origin(self) -> StoreId {
            match self {
                Self::Data => BOUNDARY_ORIGIN,
                Self::Metadata => METADATA_ORIGIN,
            }
        }
    }

    /// An event at every envelope floor the contract sets, carrying `size`
    /// opaque bytes (SY-35) in `carrier`: a type of [`MAX_EVENT_TYPE_LEN`]
    /// bytes and [`MIN_SUPPORTED_TAGS_PER_EVENT`] distinct tags of
    /// [`MAX_TAG_LEN`] bytes.
    fn event_at_the_envelope_floors(
        size: usize,
        carrier: Carrier,
        clause: &'static str,
    ) -> Result<ReplicatedEvent, Violation> {
        let event_type = EventType::new("L".repeat(MAX_EVENT_TYPE_LEN)).map_err(|error| {
            Violation::new(clause, format!("the rule's own type is invalid: {error}"))
        })?;
        let tags = (0..MIN_SUPPORTED_TAGS_PER_EVENT)
            .map(|i| Tag::new(format!("{i:0>MAX_TAG_LEN$}")))
            .collect::<Result<Tags, _>>()
            .map_err(|error| {
                Violation::new(clause, format!("the rule's own tag is invalid: {error}"))
            })?;
        let bytes = vec![0_u8; size];
        let event = match carrier {
            Carrier::Data => Event::new(event_type, bytes),
            Carrier::Metadata => {
                Event::new(event_type, Vec::new()).map(|event| event.with_metadata(bytes))
            }
        }
        .map_err(|error| {
            Violation::new(clause, format!("the rule's own event is invalid: {error}"))
        })?
        .with_tags(tags);
        Ok(ReplicatedEvent::new(
            EventId::new(carrier.origin(), SequencePosition::FIRST),
            RecordedAt::from_millis(1_800_000_000_000),
            event,
        ))
    }

    /// The guard both claims travel under: "nobody has claimed seat s1", with
    /// no position, so it is byte-identical wherever it was written.
    fn seat_guard(clause: &'static str) -> Result<AppendCondition, Violation> {
        let item = QueryItem::new([SEAT_CLAIMED], seat()).map_err(|error| {
            Violation::new(clause, format!("the rule's own query is invalid: {error}"))
        })?;
        Ok(AppendCondition::new(Query::from_item(item)))
    }

    fn seat() -> Tags {
        [Tag::from_static("seat:s1")].into_iter().collect()
    }

    /// A position-free guard naming `event_type`, for SY-30's groups.
    fn guard_on(event_type: EventType, clause: &'static str) -> Result<AppendCondition, Violation> {
        let item = QueryItem::of_types([event_type]).map_err(|error| {
            Violation::new(clause, format!("the rule's own query is invalid: {error}"))
        })?;
        Ok(AppendCondition::new(Query::from_item(item)))
    }

    /// The SY-30 origin's event at its own `position`, with a payload of its
    /// own so "the same events" means byte for byte (SY-35).
    fn grouped(position: u64, clause: &'static str) -> Result<ReplicatedEvent, Violation> {
        let at = SequencePosition::new(position)
            .ok_or_else(|| Violation::new(clause, "the rule's origin position is zero"))?;
        let event = Event::new(GROUP_WRITTEN, format!("group-{position}").into_bytes()).map_err(
            |error| Violation::new(clause, format!("the rule's own event is invalid: {error}")),
        )?;
        Ok(ReplicatedEvent::new(
            EventId::new(GROUPS_ORIGIN, at),
            RecordedAt::from_millis(1_800_000_000_000),
            event,
        ))
    }

    /// `origin`'s claim on the seat, the first event in its log.
    fn claim(origin: StoreId, clause: &'static str) -> Result<ReplicatedEvent, Violation> {
        replicated(origin, SEAT_CLAIMED, clause)
    }

    /// A reading `origin` recorded at its own `position`, carrying `data` as
    /// opaque bytes (SY-35).
    fn durable_reading(
        origin: StoreId,
        position: u64,
        data: &[u8],
        clause: &'static str,
    ) -> Result<ReplicatedEvent, Violation> {
        let position = SequencePosition::new(position)
            .ok_or_else(|| Violation::new(clause, "the rule's origin position is zero"))?;
        let event = Event::new(READING_TAKEN, data.to_vec()).map_err(|error| {
            Violation::new(clause, format!("the rule's own event is invalid: {error}"))
        })?;
        Ok(ReplicatedEvent::new(
            EventId::new(origin, position),
            RecordedAt::from_millis(1_800_000_000_000),
            event,
        ))
    }

    fn replicated(
        origin: StoreId,
        event_type: EventType,
        clause: &'static str,
    ) -> Result<ReplicatedEvent, Violation> {
        // The payload is opaque bytes and stays that way (SY-35): a distinct
        // value per origin, so "byte for byte" means something.
        let event = Event::new(event_type, origin.to_string().into_bytes())
            .map_err(|error| {
                Violation::new(clause, format!("the rule's own event is invalid: {error}"))
            })?
            .with_tags(seat());
        Ok(ReplicatedEvent::new(
            EventId::new(origin, SequencePosition::FIRST),
            RecordedAt::from_millis(1_800_000_000_000),
            event,
        ))
    }

    #[cfg(test)]
    mod tests {
        use alloc::collections::BTreeSet;

        use happenstance_sync::ReplicatedEvent;

        use super::{BYTE_CORNER_ORIGIN, batch_at_the_corner};

        /// The corner's arithmetic at its edges: no bytes, an exact multiple,
        /// a remainder of one, fewer bytes than events, and a large corner.
        #[test]
        fn a_corner_carries_exactly_its_events_and_bytes_spread_evenly() {
            let cases: [(usize, usize); 6] = [
                (1, 0),
                (128, 0),
                (128, 65_536),
                (128, 65_537),
                (3, 2),
                (10, 1_048_576),
            ];
            for (events, bytes) in cases {
                let batch = batch_at_the_corner(BYTE_CORNER_ORIGIN, events, bytes, "SY-18")
                    .expect("a corner of at least one event builds");
                let sizes: Vec<usize> = batch.events().map(ReplicatedEvent::payload_len).collect();
                let ids: BTreeSet<_> = batch.events().map(|event| event.id).collect();
                let case = format!("{events} events, {bytes} bytes");

                assert_eq!(sizes.len(), events, "{case}: the event count");
                assert_eq!(batch.payload_len(), bytes, "{case}: the payload total");
                let spread = sizes.iter().max().zip(sizes.iter().min());
                assert!(
                    spread.is_some_and(|(max, min)| max - min <= 1),
                    "{case}: sizes {sizes:?} differ by more than one byte"
                );
                assert_eq!(ids.len(), events, "{case}: every identity is distinct");
                assert!(
                    batch.groups.iter().all(|group| group.events.len() == 1),
                    "{case}: every group carries one event"
                );
            }
        }

        /// The remainder goes to the first events, one byte each.
        #[test]
        fn a_corner_with_a_remainder_lengthens_its_first_events() {
            let batch = batch_at_the_corner(BYTE_CORNER_ORIGIN, 128, 65_537, "SY-18")
                .expect("a corner of 128 events builds");
            let sizes: Vec<usize> = batch.events().map(ReplicatedEvent::payload_len).collect();
            assert_eq!(sizes.first(), Some(&513));
            assert!(sizes.iter().skip(1).all(|size| *size == 512), "{sizes:?}");
        }

        /// A corner of no events is the rule's own mistake, reported as a
        /// violation rather than a division by zero.
        #[test]
        fn a_corner_of_no_events_is_a_violation_not_a_panic() {
            for bytes in [0, 1, 65_536] {
                let built = batch_at_the_corner(BYTE_CORNER_ORIGIN, 0, bytes, "SY-18");
                assert_eq!(
                    built
                        .map(|batch| batch.payload_len())
                        .map_err(|v| v.clause()),
                    Err("SY-18"),
                    "0 events, {bytes} bytes"
                );
            }
        }
    }
}

/// Hands the complete sync rule set to `$callback`.
///
/// This family's single enumeration. `$callback` is the path of a macro that
/// accepts a comma-separated list of identifiers, and it is invoked once, with
/// every rule in [`rules`].
///
/// # Examples
///
/// ```
/// macro_rules! rule_names {
///     ($($name:ident),* $(,)?) => { [ $( stringify!($name) ),* ] };
/// }
///
/// let names = happenstance_sync_testkit::for_each_sync_peer_rule!(rule_names);
/// assert!(names.contains(&"ingest_never_rejects"));
/// ```
#[macro_export]
macro_rules! for_each_sync_peer_rule {
    // Raw token trees rather than `$cb:path`, for the reason the event-store
    // family's enumeration records: a parsed `path` cannot sit in callee
    // position inside an expression.
    ($($callback:tt)+) => {
        $($callback)+! {
            // --- Ingest never refuses (SY-1) --------------------------------
            ingest_never_rejects,

            // --- A group travels whole (SY-2) -------------------------------
            compensation_is_atomic_with_the_losing_event,

            // --- EventId order is the same on every peer (SY-23) ------------
            event_id_order_is_identical_on_every_peer,

            // --- A peer declares its own limits (SY-18) ---------------------
            peer_declares_its_own_limits,
            peer_takes_a_batch_at_its_declared_limits,

            // --- Every refusal states its class (SY-36) ---------------------
            every_refusal_states_its_class,

            // --- No refusal is condition-derived (SY-33) --------------------
            refusal_is_never_condition_derived,

            // --- Nothing waiting means nothing waiting (SY-37) --------------
            nothing_waiting_means_the_next_pull_is_empty,

            // --- An ack confirms only what is durable (SY-31) ---------------
            ack_never_confirms_a_non_durable_event,

            // --- The group decomposition survives the peer (SY-30) ----------
            push_envelope_preserves_group_boundaries,

            // --- A round trip preserves the whole log (SY-27, SY-28) --------
            round_trip_preserves_the_whole_log,

            // --- A peer never reads a payload (SY-35) -----------------------
            undecodable_bytes_survive_the_peer,

            // --- A resume token outlives its handle (SY-16) -----------------
            resume_survives_a_dropped_peer_handle,

            // --- A retention gap is reported, not silent (SY-32) ------------
            retention_gap_is_reported_not_silent,

            // --- An oversized group never holds a pull empty (SY-41) --------
            a_pull_never_stalls_behind_an_oversized_group,
        }
    };
}

/// Emits one `#[tokio::test]` per sync rule.
///
/// The caller's crate needs `tokio` with `macros` and `rt` in its
/// `dev-dependencies`. The default emitter of
/// [`sync_peer_conformance!`](crate::sync_peer_conformance).
#[macro_export]
macro_rules! emit_sync_tokio {
    ($($name:ident),* $(,)?) => {
        $(
            #[tokio::test]
            async fn $name() -> ::core::result::Result<(), $crate::Violation> {
                $crate::__private::rules::$name(__conformance_fixture)
                    .await?
                    .report(::core::stringify!($name));
                Ok(())
            }
        )*
    };
}

/// Emits one plain `#[test]` per sync rule, driven by
/// [`happenstance_testkit::block_on`].
///
/// No runtime and no `Send` bound, so this is the harness a `!Send` peer runs
/// under — and the one SY-17's rule names.
#[macro_export]
macro_rules! emit_sync_blocking {
    ($($name:ident),* $(,)?) => {
        $(
            #[test]
            fn $name() -> ::core::result::Result<(), $crate::Violation> {
                $crate::__private::block_on($crate::__private::rules::$name(__conformance_fixture))?
                    .report(::core::stringify!($name));
                Ok(())
            }
        )*
    };
}

/// Emits one `#[wasm_bindgen_test]` per sync rule.
///
/// The caller's crate needs `wasm-bindgen-test` in its `dev-dependencies`,
/// gated on `cfg(target_arch = "wasm32")`. A skip is logged through
/// `console_log!` rather than reported on stdout, which writes nowhere on that
/// target — the event-store family's `emit_wasm` says why at length.
#[macro_export]
macro_rules! emit_sync_wasm {
    ($($name:ident),* $(,)?) => {
        $(
            #[::wasm_bindgen_test::wasm_bindgen_test]
            async fn $name() -> ::core::result::Result<(), $crate::Violation> {
                let __outcome = $crate::__private::rules::$name(__conformance_fixture).await?;
                if let Some(__line) = __outcome.skip_line(::core::stringify!($name)) {
                    ::wasm_bindgen_test::console_log!("{}", __line);
                }
                Ok(())
            }
        )*
    };
}

/// Defines the emitter behind a suite macro's `attributes = [...]` form, for
/// every family in this crate.
///
/// Not promised: the form is, and this is how it is built.
/// `happenstance_testkit`'s macro of the same name says why an emitter has to be
/// written at the call site, and what the first two arguments are for. This
/// one differs because a sync rule returns a [`Violation`](crate::Violation)
/// where an event-store rule panics, and because the families here do not share
/// one name for the fixture function.
#[doc(hidden)]
#[macro_export]
macro_rules! __emitter_with_attributes {
    ($emitter:ident $d:tt $rules:ident $fixture:ident [$($attributes:tt)+]) => {
        macro_rules! $emitter {
            ($d($d name:ident),* $d(,)?) => {
                $d(
                    $($attributes)+
                    async fn $d name() -> ::core::result::Result<(), $crate::Violation> {
                        $crate::__private::$rules::$d name($fixture)
                            .await?
                            .report(::core::stringify!($d name));
                        Ok(())
                    }
                )*

                // As in `happenstance_testkit`'s macro of the same name.
                #[cfg(not(any(target_arch = "wasm32", miri)))]
                #[test]
                fn every_rule_is_a_test() {
                    $crate::__private::assert_rules_are_tests(
                        ::core::module_path!(),
                        &[$d(::core::stringify!($d name)),*],
                    );
                }
            };
        }
    };
}

/// Expands to a `[&str; N]` of the rule names, for the orphan meta-test.
///
/// Not an emitter and not promised; exported only because `macro_rules!` has no
/// other way to reach another crate's tests.
#[doc(hidden)]
#[macro_export]
macro_rules! __sync_rule_names {
    ($($name:ident),* $(,)?) => { [ $( ::core::stringify!($name) ),* ] };
}

/// Every `pub async fn` declared at the top level of this file's `rules`
/// module — the same four-space prefix `cargo xtask spec-trace` reads.
#[cfg(test)]
fn declared_rules() -> Vec<&'static str> {
    const SOURCE: &str = include_str!("sync_suite.rs");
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
/// enumerated without existing — the event-store family's `no_orphan_rules`,
/// one family over.
#[cfg(test)]
#[test]
fn no_orphan_sync_rules() {
    let registered = crate::for_each_sync_peer_rule!(crate::__sync_rule_names);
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
        "these rules are absent from `for_each_sync_peer_rule!`, so no harness runs them: \
         {orphans:?}"
    );
    let missing: Vec<_> = registered
        .iter()
        .filter(|name| !declared.contains(*name))
        .collect();
    assert!(
        missing.is_empty(),
        "these rules are registered but not declared in `sync_suite.rs`: {missing:?}"
    );
}
