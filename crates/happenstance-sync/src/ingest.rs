//! The ingest port: how a foreign identity reaches a local store.
//!
//! # The leak this exists to close
//!
//! Deferring the sync port was said to *"leak `EventId` and a tail seam back
//! into `EventStore`"*. The reasoning is easy to follow and it is worth stating
//! before the counter-argument: a replicated event arrives carrying an identity
//! its origin store minted, that identity must be preserved rather than
//! re-minted, and the only operation that writes to a store is
//! [`EventStore::append`](happenstance_core::EventStore::append) — so `append`
//! grows a `Option<EventId>` parameter, every local caller pays for a concept it
//! never uses, and replication has reached into the contract crate.
//!
//! The escape is **coherence**. Rust's orphan rule says an implementation may be
//! written by the crate that defines the trait or by the crate that defines the
//! type, and by nobody else. Turn that around and it is a growth mechanism: a
//! store adapter can acquire a new capability from *any* crate that defines a
//! trait for it, and the crate that defines the store port never has to hear
//! about it. [`IngestStore`] is that trait, it lives here, and `append` keeps
//! its signature.
//!
//! # Where the leak went
//!
//! It shrank three times, and the last one closed it.
//!
//! **The value type.** [`SequencedEvent`](happenstance_core::SequencedEvent)
//! once carried a position and an event and nothing else, so there was nowhere
//! to put an identity a peer had minted. Phase 4 closed that: it carries
//! `position`, `id`, `recorded_at` and `event`, and this module speaks the same
//! [`EventId`](happenstance_core::EventId) and
//! [`RecordedAt`](happenstance_core::RecordedAt) rather than placeholders of
//! them.
//!
//! **The write path.** That left an identity with a place to sit and no door to
//! come in through. The only `&self` operation that adds to a store is
//! `append`, and `append` mints — `happenstance-core` states that no
//! store-assigned value is ever supplied by a caller through it, which is the
//! property that keeps the contract's write path from having to distinguish "I
//! decided this" from "somebody else did and I am copying it". This crate used
//! to write `impl SendIngestStore for MemoryEventStore` — local trait, foreign
//! type — and it compiled, and every body was `todo!()`, because coherence lets
//! a crate add a trait to a foreign type and never lets it reach inside one.
//! `MemoryEventStore` mints `EventId::new(self.store_id, position)` for every
//! event it writes, and nothing outside `happenstance-core` can make it do
//! otherwise.
//!
//! **Whose door it is.** Read that last sentence the other way round and it is
//! the answer: the write path that accepts a foreign identity belongs to the
//! crate that owns the store's internals, which is the adapter — and the
//! adapters' schemas were built to take it. Each already keeps origin apart from
//! position: SQLite and the Durable Object insert with the origin columns `NULL`
//! and stamp local identity afterwards through an `IS NULL` marker that exists
//! so an ingested row is *not* restamped, and Postgres and Neon write the origin
//! pair explicitly under a unique index on it. So the ingest path need not be a
//! second write path beside `append`: it can be the adapter's existing row
//! writer, generalised to take a per-row origin, with what is ingest-only small
//! enough to list — the deduplicating conflict clause, a per-row origin and
//! recorded time, and the absence of any condition evaluation (SY-1).
//!
//! Five adapters run it, each behind its `sync` feature. On SQLite, one `INSERT`,
//! differing only in values bound. Postgres sends append's text plus a conflict
//! clause; Neon, its insert builder with that clause and a statement refusing an
//! unheld claim, in one request. The Durable Object runs append's `INSERT`, and
//! stamps the origin by an `UPDATE OR IGNORE`, in one `transactionSync` a call.
//! See `crates/happenstance-{postgres,neon,cloudflare}/src/event_store/ingest.rs`.
//!
//! The instrument is `crates/happenstance-sqlite/src/ingest_spike.rs`: this
//! trait implemented for `SqliteEventStore`, in the adapter's own crate, over
//! the same private writer `append` uses. `happenstance-core` grows nothing for
//! it and no published signature changes. That spike is the run VT-10's
//! falsifier names — *"a store adapter cannot implement `IngestStore` without
//! duplicating append's write path"*, with SQLite as the instrument — and the
//! phase-17 record states what it found.
//!
//! # What coherence still refuses
//!
//! **A third crate cannot write the impl.** `happenstance-sync-testkit`, which
//! will define neither the trait nor the store, is barred from writing it on an
//! adapter's behalf — see the `compile_fail` example on [`IngestStore`]. That is
//! not a problem for a conformance suite, which takes an implementation rather
//! than supplying one, but it does mean there is no blanket
//! `impl<S: EventStore> IngestStore for S` waiting to make this free — and after
//! the paragraphs above, no reason to want one: a blanket impl could only call
//! `append`, and `append` re-mints.
//!
//! The in-memory store is the one this leaves without an implementation.
//! `MemoryEventStore` lives in the contract crate, so the adapter-owned answer
//! would put an ingest operation in `happenstance-core` — the letter VT-10
//! forbids even where it would be additive. Its oracle is `MemoryIngestStore`,
//! a store this crate owns, behind `memory`.
//!
//! # Membership is not on this trait
//!
//! It used to carry `holds(&EventId)`. That question is
//! [`EventStore::contains_event_id`](happenstance_core::EventStore::contains_event_id),
//! which landed with the identity fields and answers it exactly, so a runner
//! binds `S: EventStore + IngestStore` and asks the store it already has. It is
//! also not a question [`ingest`](IngestStore::ingest) needs asked first:
//! deduplication happens *inside* the write, against the store's uniqueness on
//! the origin pair (VT-8), and a probe-then-write would be the race that clause
//! forbids.

use happenstance_core::{AppendCondition, Event, StoreId};

use crate::identity::{ReplicatedEvent, Watermark};

/// A store that can accept events another store already minted.
///
/// Separate from [`EventStore`](happenstance_core::EventStore) on purpose. The
/// two operations look similar and are not: an append is a *decision*, taken
/// now, against a condition checked now, by a store that assigns the identity.
/// An ingest is the recording of a decision somebody else already took and
/// already made durable, and the identity came with it.
///
/// Only a peer runner should hold one of these. Handing an `IngestStore` to
/// application code hands it the ability to forge history.
///
/// # A third crate cannot supply this impl
///
/// Coherence permits this trait's own crate, or a store's own crate, to write
/// the implementation. It permits nobody else, which is worth knowing before
/// someone plans on a blanket impl in a testkit:
///
/// ```compile_fail,E0117
/// use happenstance_sync::IngestStore;
///
/// // Foreign trait, foreign type, third crate. The orphan rule refuses.
/// impl IngestStore for happenstance_core::Event {
///     type Error = core::convert::Infallible;
/// }
/// ```
///
/// # Flavours
///
/// This is the `!Send` flavour, and generic code should bind it: the ingest path
/// on the Cloudflare side is single-threaded and cannot satisfy a `Send` bound
/// at all. Adapters that can cross threads implement [`SendIngestStore`] and get
/// this for free.
#[trait_variant::make(SendIngestStore: Send)]
pub trait IngestStore {
    /// How this store fails, stating a class so a runner never infers one.
    type Error: core::error::Error + crate::Classify + 'static;

    /// This store's own incarnation identifier.
    ///
    /// Tells "an event I minted, coming back to me" from "an event a peer
    /// minted". The first, while this store still holds it, is a skip like any
    /// other re-delivery. One that claims this identity and is *not* held means
    /// the store was restored or rewound under an identity it should have
    /// re-minted (VT-6). The ingest then writes nothing and fails with
    /// [`IngestError::UnheldOwnIdentity`], whose remedy is the re-mint (SY-38).
    ///
    /// An own event the store once held and that was removed outside the port
    /// (an operator's `DELETE`) is neither: a removal keeps the position
    /// allocator, and the store records the removed identity, so its echo is
    /// a skip and not this refusal (SY-40, provisional).
    ///
    /// `async` and fallible because a SQL store keeps its identity in a row,
    /// and reading it is I/O that can fail; a store holding it answers `Ok`.
    ///
    /// # Errors
    ///
    /// The adapter's error: the store could not read its identity, so no
    /// claim on it can be judged and ingest cannot proceed. Its [`Classify`]
    /// impl states the class.
    ///
    /// [`Classify`]: crate::Classify
    async fn store_id(&self) -> Result<StoreId, Self::Error>;

    /// Records events other stores minted, preserving their identity, together
    /// with any compensation this side writes for them.
    ///
    /// One call per pulled batch, not per event. **Each group lands atomically
    /// or not at all**, compensation included; a store may commit the whole
    /// batch as one unit, and one that can express it as one statement should.
    ///
    /// Events land **at the tail**: an ingested event is assigned the next local
    /// position like any other write, and keeps its origin's
    /// [`EventId`](happenstance_core::EventId) and
    /// [`RecordedAt`](happenstance_core::RecordedAt) unchanged. Inserting it at
    /// the position its origin gave it would rewrite history under a projection
    /// that has already read past it.
    ///
    /// No append condition is evaluated, the origin's or this store's (SY-1). A
    /// conflict is answered by the group's
    /// [`compensation`](IngestGroup::compensation), which is minted here, as
    /// ordinary local events, in the same transaction as the events it answers.
    ///
    /// Re-delivery is a no-op. A peer will offer the same event more than once —
    /// after a dropped connection, after a resume token that did not advance,
    /// after an operator re-seeds a device — and each repeat is skipped rather
    /// than appended again or rejected. The skip is decided inside the write,
    /// against the store's own uniqueness on the origin pair (VT-8), never by a
    /// lookup ahead of it. A group whose foreign events were all skipped writes
    /// no compensation either (SY-11): the first delivery already wrote it.
    ///
    /// An event removed from the store outside the port and offered again is
    /// a re-delivery too. The store records the identity of every event
    /// removed from it, and treats a recorded identity as held: skipped,
    /// counted in [`Ingested::skipped`], and never refused as an unheld own
    /// identity (SY-40, provisional).
    ///
    /// # Errors
    ///
    /// An [`IngestError`], and nothing in the call was written: a capacity
    /// refusal, an unheld own identity (see [`store_id`](Self::store_id)), a
    /// busy store, or the adapter's own failure. The one exception is a `Store`
    /// error raised after the commit was sent and its reply lost: the outcome is
    /// unknown, and re-delivery converges, as a held event is a skip. None
    /// judges the events: content is durable elsewhere, so refusing it only
    /// guarantees the logs never converge.
    async fn ingest(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<Ingested, IngestError<Self::Error>>;

    /// The highest origin position this store holds from each origin store.
    ///
    /// This is what a spoke sends as its resume position and what a hub answers
    /// a pull against. It is derived from the log rather than stored as a
    /// separate counter, so it cannot drift from what was actually written.
    ///
    /// # Errors
    ///
    /// The adapter's error if the watermark cannot be computed.
    async fn watermark(&self) -> Result<Watermark, Self::Error>;
}

/// One atomic unit of an [`ingest`](IngestStore::ingest): foreign events, and
/// the local compensation this side writes for them.
///
/// Borrowed rather than owned. The runner already holds the pulled batch, and
/// an ingest that took `Vec`s would make it clone every payload to hand them
/// over for the length of one call.
///
/// `#[non_exhaustive]`, so a group is built with [`IngestGroup::new`] outside
/// this crate, and [`guard`](Self::guard) joined it without breaking a literal.
/// The guard is evidence (SY-6): stored with the group, never evaluated, and
/// handed back by [`read_groups`](crate::WriteGroupStore::read_groups).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct IngestGroup<'a> {
    /// Events another store minted, each carrying its origin identity and
    /// recorded time.
    pub events: &'a [ReplicatedEvent],
    /// Events this store writes in answer to them, minted here.
    ///
    /// Written in the same transaction as [`events`](Self::events) (SY-2), and
    /// only when at least one of those was new (SY-11). Empty for a group that
    /// needs no answer, which is most of them.
    pub compensation: &'a [Event],
    /// The condition the origin wrote [`events`](Self::events) under: evidence
    /// only, never evaluated (SY-1, SY-6).
    ///
    /// A store that implements [`WriteGroupStore`](crate::WriteGroupStore)
    /// keeps it with the group, so a relay forwards it with the events (SY-30).
    pub guard: Option<&'a AppendCondition>,
}

impl<'a> IngestGroup<'a> {
    /// A group of foreign `events`, answered by `compensation`, carrying no
    /// guard.
    #[must_use]
    pub const fn new(events: &'a [ReplicatedEvent], compensation: &'a [Event]) -> Self {
        Self {
            events,
            compensation,
            guard: None,
        }
    }

    /// The same group, carrying the origin's `guard`.
    #[must_use]
    pub const fn with_guard(mut self, guard: Option<&'a AppendCondition>) -> Self {
        self.guard = guard;
        self
    }

    /// The guard a store keeps with this group: the origin's
    /// [`guard`](Self::guard) when it is **position-free**, and none when any
    /// of its clauses carries an `after`.
    ///
    /// SY-6 refuses a condition carrying a position-relative boundary as ingest
    /// input, and ADR-0114 (i) says what *refused* means: not kept. An `after`
    /// names a position in the origin's numbering, which means nothing in the
    /// receiver's, so a relay that forwarded it would hand the next store a
    /// boundary that is wrong there too (ES-29). The events still land — ingest
    /// never refuses a fact (SY-1) — and the group is recorded with no guard, so
    /// [`read_groups`](crate::WriteGroupStore::read_groups) hands back `None`
    /// for it. Every [`IngestStore`] in this workspace records what this
    /// returns, never [`guard`](Self::guard) itself.
    #[must_use]
    pub fn kept_guard(&self) -> Option<&'a AppendCondition> {
        self.guard
            .filter(|guard| guard.guards().iter().all(|clause| clause.after.is_none()))
    }
}

/// What one [`ingest`](IngestStore::ingest) did, summed across its groups.
///
/// Counts, not positions. A runner decides what to do next from how much landed
/// and how much was already here; where it landed locally is arrival order,
/// unrelated to anything the runner tells a peer (SY-19), and a store that
/// writes a batch in one statement should not be made to report per-row
/// positions to satisfy a field nobody reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Ingested {
    /// Foreign events appended to the local log.
    pub appended: usize,
    /// Foreign events skipped because this store holds their identity, or
    /// once held it and recorded its removal (SY-40).
    ///
    /// One count for both on purpose: a separate count of removed identities
    /// would be a port value reporting unheld history, which ES-39 rules out.
    pub skipped: usize,
    /// Compensation events written, minted here.
    pub compensated: usize,
    /// Every identity in the call that this store holds with **different**
    /// content: another type, payload, metadata, tag or recorded time (SY-42).
    ///
    /// Each was skipped, and is counted in [`skipped`](Self::skipped) too. A
    /// true re-delivery is never here, nor is an identity recorded as removed,
    /// whose content is gone. Empty means every skip was a re-delivery.
    ///
    /// An identity here names two events. That happens when a store goes back
    /// past events it has already synced, as a restored backup does, and then
    /// appends: the positions it assigns were taken. Neither side can be
    /// repaired by the port. An application that wants its own event on both
    /// sides reads it here and appends it again, which gives it a fresh
    /// identity and leaves this log holding the fact twice.
    pub diverged: alloc::collections::BTreeSet<happenstance_core::EventId>,
}

// Declared last rather than beside the `use`s above, so that the lines of this
// file keep the numbers the specification cites.
mod error;
pub use error::IngestError;

#[cfg(test)]
mod tests {
    use happenstance_core::{AppendCondition, Query, QueryItem};

    use super::IngestGroup;

    #[test]
    fn a_new_group_carries_no_guard_until_one_is_given() {
        let guard = AppendCondition::new(Query::from_item(
            QueryItem::of_types(["Shipped"]).expect("a valid item"),
        ));

        let bare = IngestGroup::new(&[], &[]);
        let guarded = bare.with_guard(Some(&guard));

        assert_eq!(bare.guard, None);
        assert_eq!(guarded.guard, Some(&guard));
    }

    #[test]
    fn a_position_free_guard_is_kept_and_one_carrying_after_is_not() {
        let item = || QueryItem::of_types(["Shipped"]).expect("a valid item");
        let free = AppendCondition::new(Query::from_item(item()));
        let relative = AppendCondition::new(Query::from_item(item())).and_guard(
            Query::from_item(item()),
            happenstance_core::SequencePosition::new(3),
        );

        assert_eq!(IngestGroup::new(&[], &[]).kept_guard(), None);
        assert_eq!(
            IngestGroup::new(&[], &[])
                .with_guard(Some(&free))
                .kept_guard(),
            Some(&free)
        );
        // One clause carrying `after` is enough: the condition is refused whole.
        assert_eq!(
            IngestGroup::new(&[], &[])
                .with_guard(Some(&relative))
                .kept_guard(),
            None
        );
    }
}
