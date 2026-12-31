//! The command loop: read, decide, append, retry on contention.
//!
//! One private policy and three public doors. [`commit_with`] takes a codec,
//! [`commit_with_metadata`] metadata as well, and `commit` is JSON in a line.

use core::num::NonZeroU32;

use happenstance_core::bytes::Bytes;
use happenstance_core::{
    AppendCondition, AppendError, Event, EventStore, EventType, InvalidQuery, Query, ReadOptions,
    SequencePosition, Tags,
};

use crate::boundary::Boundary;
use crate::codec::{Codec, CodecError, encode_tagged};
use crate::domain::DomainEvent;
use crate::runner::next_event;
use crate::sealed::Internal;
use crate::trace;

/// How many times a command may be attempted before it gives up.
///
/// A required argument, because a loop whose only exit is success is a hang
/// with better manners, and a caller who cannot see the bound cannot budget
/// for it. A hidden three lost to it: it would have made every command's worst
/// case a number nobody wrote down.
///
/// `NonZeroU32` rather than `u32`, because `attempts(0)` has no honest meaning.
///
/// ```
/// use core::num::NonZeroU32;
/// use happenstance::Retry;
///
/// // At most three attempts, or exactly one.
/// let bounded = Retry::attempts(NonZeroU32::new(3).unwrap());
/// let no_retry = Retry::once();
/// # let _ = (bounded, no_retry);
/// ```
///
/// The unbounded spelling does not compile, which is the point:
///
/// ```compile_fail
/// // compile_fail: retry_takes_no_zero
/// let _ = happenstance::Retry::attempts(0);
/// ```
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Retry {
    attempts: NonZeroU32,
}

impl Retry {
    /// At most `n` attempts, the first one included.
    #[must_use]
    pub const fn attempts(n: NonZeroU32) -> Self {
        Self { attempts: n }
    }

    /// Exactly one attempt: submit once, and report contention as it is.
    #[must_use]
    pub const fn once() -> Self {
        Self {
            attempts: NonZeroU32::MIN,
        }
    }

    /// The bound this value carries. Crate-internal: the observable part is
    /// [`Committed::attempts`], and one reading of a bound is enough.
    pub(crate) const fn limit(self) -> u32 {
        self.attempts.get()
    }
}

/// What a committed command did: where it landed, and how hard it was.
///
/// A named struct rather than a tuple, because `attempts` is exactly the field
/// a later observability pass wants to grow and a tuple freezes the arity.
/// Readable, not fabricable: the fields are public and `#[non_exhaustive]`
/// blocks the struct literal, so a fourth field is not a breaking change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "a Committed says where the events landed and how many attempts it took"]
#[non_exhaustive]
pub struct Committed {
    /// The position the store assigned the **last** appended event.
    pub position: SequencePosition,
    /// How many appends were submitted, including the one that succeeded.
    ///
    /// `1` on an uncontended commit. This is the observable proof that the
    /// retry ran, and the only part of the loop's per-attempt state that is
    /// public.
    pub attempts: u32,
}

/// What a command did, when it did not fail.
///
/// **Two success shapes, because a decision that produces no events is not a
/// failure and was reported as one.** Until `0.2.0` an empty `Vec` from the
/// closure reached `EventStore::append`, which refuses an empty batch (ES-20),
/// so *"nothing to do here"* — the single commonest shape of an idempotent
/// command — came back as [`CommandError::Append`] carrying `NoEvents`. A
/// caller had to know that one `AppendError` variant meant *your decision was
/// fine* and every other meant *your store is not*.
///
/// # Why an enum, rather than an `Option` or a field
///
/// It puts the choice at **compile time on every call site**, which is where
/// the bug it catches lives. Forgetting to `push` into the decided `Vec` is an
/// ordinary mistake with no local symptom: the command returns `Ok`, the caller
/// carries on, and the events are simply not there. As an enum, that path
/// cannot be read without naming it. `Option<Committed>` would have the same
/// shape and none of the vocabulary — `None` is the answer to a question, and
/// *"was anything appended"* is not one this type wants a caller to have to
/// reconstruct.
///
/// No `#[non_exhaustive]`, deliberately, and [RS-13-5] is the reason: this enum
/// is designed not to grow. A command either appended or it did not, and the
/// attribute would cost every downstream `match` a `_ =>` arm forever while
/// permanently silencing the report an author of a third variant would want.
///
/// [RS-13-5]: https://github.com/Wet-Ink-Corporation/happenstance/blob/main/standards/rust/13-sealing-and-exhaustiveness.md
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "a CommandOutcome says whether anything was appended, and a \
              decision that appended nothing is not a decision that failed"]
pub enum CommandOutcome {
    /// The decision produced events and the store accepted them.
    Committed(Committed),

    /// The decision produced no events, so nothing was appended.
    ///
    /// The store was read and the condition was never submitted, because there
    /// was nothing to condition. This is the ordinary answer for an idempotent
    /// command whose work is already done — the second call of a *"grant this
    /// once"* handler, a reconciliation that found nothing to reconcile.
    ///
    /// **It is not a refusal**, and the distinction is worth keeping: a
    /// refusal is the caller's own type travelling in
    /// [`CommandError::Refused`], and it means *the decision said no*. This
    /// means the decision said nothing.
    Nothing,
}

impl CommandOutcome {
    /// The commit, if there was one.
    ///
    /// A convenience for a caller who genuinely does not care — a metric, a
    /// log line. It does not defeat the point of the enum: the `Option` still
    /// has to be opened, so the second shape cannot be read past by accident,
    /// and a caller who *should* branch is not helped into not branching.
    #[must_use]
    pub const fn committed(self) -> Option<Committed> {
        match self {
            Self::Committed(committed) => Some(committed),
            Self::Nothing => None,
        }
    }
}

/// Why a command did not commit.
///
/// The vocabulary is the contract's, extended by two type parameters and never
/// duplicated: `E` is the store's own error and `D` is the caller's own
/// refusal, both carried as typed sources. There is no `happenstance`-local
/// re-spelling of `ConditionViolated`, and no payload is a string.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CommandError<E: core::error::Error + 'static, D: core::error::Error + 'static> {
    /// The boundary constrains neither event types nor tags.
    ///
    /// Absorbed with `#[from]`, so a first program writes no extra `?` for it.
    #[error(transparent)]
    Boundary(#[from] InvalidQuery),

    /// The store failed while the decision model was being read.
    ///
    /// Not retried: a read failure is not the DCB concurrency signal.
    #[error("reading the decision model failed")]
    Read(#[source] E),

    /// The store failed the append for its own reasons.
    ///
    /// A violated condition and a busy refusal route to a retry; everything
    /// else is this, and is never retried. That includes an append whose
    /// outcome the store could not vouch for: it may have landed, so taking the
    /// decision again could apply it twice.
    /// A message plus `#[source]` rather than `#[error(transparent)]`, because
    /// transparent forwards the *inner* error's source and would drop the
    /// `AppendError` itself out of the chain a caller reports from.
    #[error("appending the decided events failed")]
    Append(#[source] AppendError<E>),

    /// An event the read nominated could not be decoded.
    ///
    /// The position names *which* event, because a disagreement between a
    /// domain type's `EVENT_TYPES` and the fold that reads them is otherwise
    /// invisible.
    #[error("decoding the event at position {position} failed")]
    Decode {
        /// Where the offending event sits in the store's order.
        position: SequencePosition,
        /// The codec's own refusal.
        #[source]
        source: CodecError,
    },

    /// An event the decision produced could not be encoded.
    ///
    /// **Nothing was appended.** Encoding happens before the single
    /// irreversible act.
    #[error("encoding a `{event_type}` payload failed")]
    Encode {
        /// The event type whose payload could not be written.
        event_type: EventType,
        /// The codec's own refusal.
        #[source]
        source: CodecError,
    },

    /// The decision refused, and nothing was appended.
    ///
    /// Not an error of this library: the caller's own type, carried faithfully.
    #[error("the decision refused")]
    Refused(#[source] D),

    /// A decided event does not match the boundary the decision was read on.
    ///
    /// **Nothing was appended.** The check runs after the closure returns and
    /// before the single irreversible act.
    ///
    /// # The lost update this refuses
    ///
    /// A command reads a query, decides, and appends conditioned on *that same
    /// query* matching nothing new. If an appended event does not itself match
    /// the query, the boundary does not contain what the boundary just wrote:
    /// the next command over it reads a log that does not include this event,
    /// decides as though it never happened, and its append condition is
    /// satisfied. Two commands both succeed and the invariant they shared is
    /// gone, with no failure anywhere.
    ///
    /// The shape is ordinary rather than exotic. An event type whose `tags()`
    /// returns [`Tags::empty`] inside a model with a real scope produces it on
    /// the first append, and two of this crate's own rendered doctests taught
    /// exactly that spelling until `0.2.0`.
    ///
    /// # What it does not catch
    ///
    /// `Query::Items` matches on **any** item, so on a composite boundary an
    /// event that matches one member satisfies this check even if it belongs to
    /// another member's scope. That is a real residual and it is the union
    /// grain of the derived query rather than a gap in the check — closing it
    /// means asking which *member* an event belongs to, which the boundary does
    /// not currently say. It is recorded here rather than in a comment because
    /// a caller reading this variant is exactly who needs to know its edge.
    #[error("a decided `{event_type}` event is outside the boundary it was decided on")]
    OutsideBoundary {
        /// The event type that does not match.
        event_type: EventType,
        /// The tags it carried, which are the half a caller usually has to fix.
        tags: Tags,
    },

    /// Every attempt was contended.
    ///
    /// A distinct outcome from a store failure and from a refusal. Contended
    /// means one of two answers from the store, attempt by attempt: the
    /// condition was violated, or the store was busy and wrote nothing. The
    /// last one travels along, so nothing is swallowed. It is always
    /// [`AppendError::ConditionViolated`] or [`AppendError::Busy`], and
    /// [`AppendError::is_busy`] says which.
    ///
    /// The whole [`AppendError`] rather than a
    /// [`ConditionViolated`](crate::ConditionViolated), because a busy store's
    /// refusal carries the adapter's own error. Narrowing it to a violation
    /// would drop exactly the diagnostic an operator needs to tell a hot
    /// boundary from a store that is under-provisioned.
    #[error("the boundary was contended on all {attempts} attempts")]
    Exhausted {
        /// The bound that was reached.
        attempts: u32,
        /// The last attempt's refusal, carried for reporting.
        ///
        /// A violated condition, hint and all, or a busy refusal carrying the
        /// adapter's error.
        #[source]
        source: AppendError<E>,
    },
}

/// Reads, decides, appends under a condition, and retries on contention.
///
/// JSON payloads. For any other encoding use [`commit_with`], which is this
/// function with the codec spelled out: there is one implementation of the
/// policy below and both doors go through it.
///
/// Bound on [`EventStore`], the flavour that does **not** require `Send`, so a
/// store held through an `Rc` on a single-threaded edge runtime is accepted
/// here. It is the weaker requirement of the two, and the blanket impl means a
/// `Send` store satisfies it as well — binding the other way round would have
/// locked out `wasm32` for no gain.
///
/// # The retry policy
///
/// On a violated condition the loop goes back to step one. It re-derives the
/// query, re-reads the store, folds a **fresh clone** of the boundary you
/// handed it, and calls your closure again with that new state. It never
/// re-uses a stale fold, never re-submits the previous attempt's events, and
/// never mutates your value. The bound is `retry`, it is a required argument,
/// and running out is [`CommandError::Exhausted`] rather than a hang.
///
/// **A busy refusal takes the same path, inside the same bound.**
/// [`AppendError::Busy`] means the store refused before the batch took any
/// effect, so the attempt wrote nothing and deciding again is safe. The loop
/// re-reads and re-decides rather than re-submitting the refused batch. A
/// verbatim resubmission would also be safe, because the condition still guards
/// it, but it would make this loop two policies to save one read. And a store
/// busy enough to refuse is one where other writers are landing, so the fresh
/// read is the one likely to spare the next attempt a violation. There is no
/// backoff between attempts, for either answer: an adapter that reports `Busy`
/// has already waited out its own bound. Every other append error is returned
/// at once, never retried.
///
/// **This is not the retry-safety of a verbatim resubmission, and collapsing
/// the two is a lost update.** Re-sending the *same* events under the *same*
/// condition asks "did my write land?"; this loop asks "what should I decide
/// now?", and the answer is allowed to differ. A loop that replayed the first
/// attempt's events against a store that had moved would overwrite a decision
/// somebody else had already committed.
///
/// Every attempt's condition is anchored on **that attempt's own read**, never
/// on what a previous `append` returned: positions may have gaps, and another
/// writer may hold one below a returned value that this caller never saw.
///
/// The alternative that lost: branching the retry on
/// `ConditionViolated::conflicting_position` being `Some`. It works against an
/// in-process store and never retries against one reached over one-shot HTTP,
/// which reports `None` conformantly. The hint is carried into the returned
/// error and never consulted.
///
/// # Errors
///
/// * [`CommandError::Boundary`] if the boundary constrains nothing.
/// * [`CommandError::Read`] if the store fails during the read.
/// * [`CommandError::Decode`] if a nominated event cannot be decoded.
/// * [`CommandError::Refused`] if your closure returns `Err`. Nothing is
///   appended.
/// * [`CommandError::Encode`] if a decided event cannot be encoded. Nothing is
///   appended.
/// * [`CommandError::OutsideBoundary`] if a decided event does not match the
///   boundary it was decided on. Nothing is appended.
/// * [`CommandError::Append`] if the store fails the append for its own
///   reasons.
/// * [`CommandError::Exhausted`] if every attempt was contended: its condition
///   was violated, or the store was busy and wrote nothing.
///
/// A decision that produces no events is **not** in this list: it is
/// [`CommandOutcome::Nothing`], which is a success.
#[cfg(feature = "json")]
#[cfg_attr(docsrs, doc(cfg(feature = "json")))]
pub async fn commit<S, B, D, F>(
    store: &S,
    boundary: B,
    retry: Retry,
    decide: F,
) -> Result<CommandOutcome, CommandError<S::Error, D>>
where
    S: EventStore,
    B: Boundary + Clone,
    D: core::error::Error + 'static,
    F: FnMut(&B) -> Result<Vec<B::Event>, D>,
{
    commit_with(store, boundary, &crate::codec::Json, retry, decide).await
}

/// The command loop, with a codec of your own.
///
/// The ungated door, over the one policy: `commit` is this function with
/// `Json` already chosen, and exists beside it so that a first program names a
/// domain before it names an encoding. One entry point always taking `&C` lost
/// for exactly that reason.
///
/// A codec of your own is welcome here and carries one limit worth reading
/// before you commit a log to it: [`Codec`]'s *Reading a tag this build did
/// not write*. In short, the events it tags are readable by a build holding
/// that codec, or one holding a codec that claims the tag through
/// [`Codec::reads_tag`], and by nothing else. So a codec of your own is safe
/// as a log's only codec, and safe alongside others as long as whatever you
/// read with says which tags it can read — what it is not is discoverable by a
/// build that was never told.
///
/// Bound on [`EventStore`], the flavour that does **not** require `Send`, so an
/// `Rc`-backed store on a single-threaded edge runtime is accepted — and a
/// `Send` store is too, through the blanket impl. Spawning this loop onto a
/// multi-threaded runtime works without any further bound: the store error is
/// collapsed to a control decision before the next read's await, so nothing
/// unbounded is alive across a suspension point.
///
/// Each event is folded as the store yields it and then dropped, so the loop
/// holds one event at a time however long the boundary is. What the store keeps
/// behind the stream is its own affair: `happenstance-sqlite` reads a page at a
/// time, and `MemoryEventStore` selects every match before it yields the first.
/// The time a decision takes still grows with its boundary, and the read stays
/// open while your `apply` runs, so an `apply` that is slow holds it longer.
///
/// On a violated condition, or a busy refusal that wrote nothing, it
/// re-derives the query, re-reads the store, folds a **fresh clone** of the
/// boundary you handed it and calls your closure again — never re-using a
/// stale fold, never re-submitting the previous attempt's events, and never
/// mutating your value. The bound is `retry`, and
/// running out is [`CommandError::Exhausted`] rather than a hang. **That is not
/// the retry-safety of a verbatim resubmission, and collapsing the two is a
/// lost update.** Every attempt's condition is anchored on that attempt's own
/// read.
///
/// The links to this crate's other pages are deliberately spelled without
/// backtick links where the target is feature-gated: an intra-doc link that
/// resolves in only some configurations is a hard rustdoc error.
///
/// # Errors
///
/// The full set is on [`CommandError`], and every variant is actionable at
/// this call site.
pub async fn commit_with<S, B, C, D, F>(
    store: &S,
    boundary: B,
    codec: &C,
    retry: Retry,
    decide: F,
) -> Result<CommandOutcome, CommandError<S::Error, D>>
where
    S: EventStore,
    B: Boundary + Clone,
    C: Codec,
    D: core::error::Error + 'static,
    F: FnMut(&B) -> Result<Vec<B::Event>, D>,
{
    run(store, boundary, codec, None, retry, decide).await
}

/// The command loop, writing metadata of your own beside every event.
///
/// [`commit_with`] in every other respect: the same reads, retries and
/// refusals. `metadata` is what a command knows and its events do not say,
/// such as who acted, or the request that caused it. Every event the decision
/// produces carries the same bytes, on every attempt.
///
/// ```
/// use happenstance::{Json, Retry, commit_with_metadata};
/// # use happenstance::{Boundary, EventStore};
///
/// #[derive(serde::Serialize)]
/// struct Provenance<'a> { actor: &'a str, correlation: &'a str }
///
/// # async fn handle<S: EventStore, B: Boundary + Clone>(
/// #     store: &S, boundary: B, taken: fn() -> Vec<B::Event>,
/// # ) -> Result<(), Box<dyn core::error::Error>> {
/// let who = Provenance { actor: "u-81", correlation: "req-7" };
/// let who = serde_json::to_vec(&who)?;
/// let outcome = commit_with_metadata(
///     store, boundary, &Json, who, Retry::once(),
///     |_| Ok::<_, core::convert::Infallible>(taken()),
/// ).await?;
/// # let _ = outcome; Ok(()) }
/// ```
///
/// # Reading it back
///
/// A projection reads it from [`Delivered::metadata`], and a decision model by
/// overriding [`DecisionModel::apply_delivered`]. A query cannot select on it:
/// what a boundary has to find belongs in a tag.
///
/// # What to put in it
///
/// The bytes are yours, and nothing here reads them. Version them as you would
/// a payload, because an event keeps the shape it was written with. Metadata
/// is stored for good and is copied to every synced store, so a person's name
/// or address belongs here no more than it does in a tag: carry an opaque id.
///
/// It is stored after this crate's own codec tag, and the two together count
/// against the store's metadata ceiling. An event written by a merge rule or
/// an import takes the same bytes through [`encode_event`].
///
/// # Errors
///
/// [`commit_with`]'s. A store whose metadata ceiling this crosses refuses the
/// append as [`CommandError::Append`].
///
/// [`Delivered::metadata`]: crate::Delivered::metadata
/// [`DecisionModel::apply_delivered`]: crate::DecisionModel::apply_delivered
/// [`encode_event`]: crate::encode_event
pub async fn commit_with_metadata<S, B, C, D, F>(
    store: &S,
    boundary: B,
    codec: &C,
    metadata: impl Into<Bytes>,
    retry: Retry,
    decide: F,
) -> Result<CommandOutcome, CommandError<S::Error, D>>
where
    S: EventStore,
    B: Boundary + Clone,
    C: Codec,
    D: core::error::Error + 'static,
    F: FnMut(&B) -> Result<Vec<B::Event>, D>,
{
    let metadata = metadata.into();
    run(store, boundary, codec, Some(&metadata), retry, decide).await
}

/// The one policy, behind every door above, inside the command's span.
async fn run<S, B, C, D, F>(
    store: &S,
    boundary: B,
    codec: &C,
    metadata: Option<&Bytes>,
    retry: Retry,
    decide: F,
) -> Result<CommandOutcome, CommandError<S::Error, D>>
where
    S: EventStore,
    B: Boundary + Clone,
    C: Codec,
    D: core::error::Error + 'static,
    F: FnMut(&B) -> Result<Vec<B::Event>, D>,
{
    let span = trace::commit();
    let mut attempts = 0_u32;
    let work = decide_until_appended(
        &mut attempts,
        store,
        boundary,
        codec,
        metadata,
        retry,
        decide,
    );
    let outcome = span.wrap(work).await;

    // Once, here, for every answer. A refusal or "nothing to do" after four
    // contended attempts is contention too, and recording inside the loop is
    // how one of its many exits comes to say nothing. A command dropped before
    // it answers records no count; its `append` spans still say each attempt.
    let position = match &outcome {
        Ok(CommandOutcome::Committed(committed)) => Some(committed.position),
        Ok(CommandOutcome::Nothing) | Err(_) => None,
    };
    trace::decided(&span, attempts, position);
    outcome
}

/// Reads, decides and appends until an append lands or the budget is spent.
///
/// `attempts` starts at zero and counts the attempts begun. It is the caller's,
/// because most endings here are errors, and most errors do not carry it.
async fn decide_until_appended<S, B, C, D, F>(
    attempts: &mut u32,
    store: &S,
    boundary: B,
    codec: &C,
    metadata: Option<&Bytes>,
    retry: Retry,
    mut decide: F,
) -> Result<CommandOutcome, CommandError<S::Error, D>>
where
    S: EventStore,
    B: Boundary + Clone,
    C: Codec,
    D: core::error::Error + 'static,
    F: FnMut(&B) -> Result<Vec<B::Event>, D>,
{
    loop {
        *attempts = attempts.saturating_add(1);
        let attempts = *attempts;

        // A fresh clone every attempt. `DecisionModel: Clone` exists for this:
        // re-using the previous attempt's value with a "reset" is how a stale
        // field survives a retry. `retry_refolds_from_pristine_state` is what
        // rejects hoisting this line out of the loop — and it only does so
        // because its store is seeded, so the fold has a state to be stale.
        let mut model = boundary.clone();
        let query = model.query()?;

        // Beside the query and from the same model, so the fold asks what the
        // read asked. For the read and not for each event, and again on every
        // attempt: NF-002's freshness is per read, and this is a read.
        let nomination = model.nominate(Internal)?;

        // Folded as it arrives and never gathered, so the boundary's length is
        // bounded by the store and not by this process's memory. The stream is
        // dropped with this block: a store may hold a read open behind it, and
        // neither the caller's closure nor the append should run under one.
        let anchor = {
            let mut events = core::pin::pin!(store.read(&query, ReadOptions::new()));
            let mut last = None;
            while let Some(read) = next_event(events.as_mut()).await {
                let event = read.map_err(CommandError::Read)?;
                model
                    .absorb_nominated(Internal, &nomination, &event, codec)
                    .map_err(|source| CommandError::Decode {
                        position: event.position,
                        source,
                    })?;
                last = Some(event.position);
            }
            last
        };

        let decided = decide(&model).map_err(CommandError::Refused)?;

        // Before `encode`, and before the append that would refuse an empty
        // batch as `AppendError::NoEvents`. ES-20's refusal is the store's and
        // is correct; what was wrong was routing a *decision* through it, so
        // that "nothing to do" arrived as a store error. Returning here is what
        // makes `CommandOutcome::Nothing` reachable at all.
        //
        // No retry: contention is a property of an append, and there is none.
        if decided.is_empty() {
            return Ok(CommandOutcome::Nothing);
        }

        // The decision has to land inside the boundary it was taken on, or the
        // condition guards a set the events are not in. `query` is still live
        // here and is moved into the condition below, which is the whole reason
        // the check sits between the two.
        let batch = encode::<B::Event, C, S::Error, D>(&decided, codec, metadata, &query)?;

        // From the read, and only from the read.
        let condition = AppendCondition::new(query).after_every_guard_opt(anchor);

        let append = trace::append(attempts, batch.len());
        match append.wrap(store.append(&batch, Some(&condition))).await {
            Ok(position) => {
                return Ok(CommandOutcome::Committed(Committed { position, attempts }));
            }
            Err(err) => {
                // The error is collapsed to a control decision here, and
                // dropped before the next read's await. `S::Error` carries no
                // `Send` bound (ADR-0009), so binding it across that suspension
                // point would make the whole future `!Send` — and every
                // single-threaded test would still pass. `tests/flavours.rs` is
                // what rejects that shape.
                // Two answers mean "decide again", and they share one bound:
                // a violated condition, and a busy refusal that wrote nothing
                // (ES-43). Anything else may have landed, or will never land,
                // and is not this loop's to retry.
                if !(err.is_condition_violated() || err.is_busy()) {
                    return Err(CommandError::Append(err));
                }
                if attempts >= retry.limit() {
                    return Err(CommandError::Exhausted {
                        attempts,
                        source: err,
                    });
                }
                trace::deciding_again(attempts, err.is_busy());
            }
        }
    }
}

/// Encodes one decision's events, tagging each with the codec that wrote it.
///
/// Also the one place each event is checked against `query`, the boundary the
/// decision was read on. Two jobs in one loop rather than two, and the reason
/// is [`DomainEvent::tags`]: it returns an owned [`Tags`] by value, so a
/// separate checking pass would build every event's tags twice. Here they are
/// built once, tested, and moved into the event.
pub(crate) fn encode<E, C, S, D>(
    decided: &[E],
    codec: &C,
    metadata: Option<&Bytes>,
    query: &Query,
) -> Result<Vec<Event>, CommandError<S, D>>
where
    E: DomainEvent,
    C: Codec,
    S: core::error::Error + 'static,
    D: core::error::Error + 'static,
{
    let mut batch = Vec::with_capacity(decided.len());
    for event in decided {
        let event_type = event.event_type();
        let tags = event.tags();

        // `Query::matches` rather than a second predicate spelled from the same
        // two inputs — the same argument `Boundary::absorb` already makes about
        // its own nomination check. A second vocabulary for "is this event in
        // this boundary" is a second place for the answer to differ.
        if !query.matches(&event_type, &tags) {
            return Err(CommandError::OutsideBoundary { event_type, tags });
        }

        // A copy of the type, because the event takes one and the error names
        // it. A declared type borrows a `'static` name, so it allocates nothing.
        let encoded = encode_tagged(event, event_type.clone(), tags, codec, metadata)
            .map_err(|source| CommandError::Encode { event_type, source })?;
        batch.push(encoded);
    }
    Ok(batch)
}

#[cfg(test)]
mod tests {
    use core::convert::Infallible;
    use core::num::NonZeroU32;

    use happenstance_core::bytes::Bytes;
    use happenstance_core::{EventType, MemoryEventStore, SequencePosition, Tags};

    use super::{Retry, commit_with};
    use crate::{Codec, CodecError, DecisionModel, DomainEvent};

    // -----------------------------------------------------------------------
    // The smallest domain a command can be run against
    // -----------------------------------------------------------------------

    /// One declared type, one variant, one fold arm.
    ///
    /// Deliberately neither `src/tests.rs`'s `Ticket` nor the doctests' `Seat`:
    /// a change to one fixture must not quietly repair another.
    #[derive(Debug, serde::Serialize, serde::Deserialize)]
    enum Turnstile {
        Passed,
    }

    const PASSED: EventType = EventType::from_static("TurnstilePassed");

    impl DomainEvent for Turnstile {
        const EVENT_TYPES: &'static [EventType] = &[PASSED];

        fn event_type(&self) -> EventType {
            PASSED
        }

        fn tags(&self) -> Tags {
            gate_tags()
        }

        fn encode<C: Codec>(&self, codec: &C) -> Result<Bytes, CodecError> {
            codec.encode(self)
        }

        fn decode<C: Codec>(
            codec: &C,
            _event_type: &EventType,
            data: &Bytes,
        ) -> Result<Self, CodecError> {
            codec.decode(data)
        }
    }

    #[derive(Debug, Clone)]
    struct Gate {
        scope: Tags,
        passed: u32,
    }

    impl DecisionModel for Gate {
        type Event = Turnstile;

        fn scope(&self) -> &Tags {
            &self.scope
        }

        // No `_ =>` arm: a second variant is a compile error here.
        fn apply(&mut self, event: Self::Event) {
            match event {
                Turnstile::Passed => self.passed += 1,
            }
        }
    }

    fn gate_tags() -> Tags {
        Tags::from_pairs([("gate", "north")]).expect("a valid tag pair")
    }

    /// A real codec, so the loop's encode step encodes something.
    ///
    /// Tagged `wire` rather than `json` so this module needs no feature the
    /// contract's in-memory store does not already need.
    struct Wire;

    impl Codec for Wire {
        const TAG: &'static str = "wire";

        fn encode<T: serde::Serialize>(&self, value: &T) -> Result<Bytes, CodecError> {
            serde_json::to_vec(value)
                .map(Bytes::from)
                .map_err(|err| CodecError::Encode(Box::new(err)))
        }

        fn decode<T: serde::de::DeserializeOwned>(&self, data: &[u8]) -> Result<T, CodecError> {
            serde_json::from_slice(data).map_err(|err| CodecError::Decode(Box::new(err)))
        }
    }

    /// An uncontended commit reports `1`, and reports it from the loop.
    ///
    /// Driven through `commit_with` rather than asserted off a `Committed`
    /// literal, which would only prove that field assignment works. This
    /// rejects a counter read before its increment (`0`), one seeded at the
    /// retry bound (`Retry::once()` here, so a bound-shaped answer is still
    /// `1` — hence the second assertion), and a `position` that is anything
    /// other than what the store assigned.
    #[tokio::test]
    async fn first_try_reports_one_attempt() {
        let store = MemoryEventStore::new();
        let gate = Gate {
            scope: gate_tags(),
            passed: 0,
        };

        let done = commit_with(&store, gate, &Wire, Retry::once(), |gate: &Gate| {
            assert_eq!(
                gate.passed, 0,
                "an empty store folded into a non-zero state"
            );
            Ok::<_, Infallible>(vec![Turnstile::Passed])
        })
        .await
        .expect("an uncontended commit")
        .committed()
        .expect("the decision produced events, so the command committed");

        assert_eq!(done.attempts, 1, "an uncontended commit is one attempt");
        // Compared against the position the store actually assigned, never a
        // literal: the specification permits gaps.
        let held = store.snapshot();
        let first = held.first().expect("one event landed");
        assert_eq!(first.position, done.position);
    }

    // An inherent method shadows a trait method when the bound holds, and
    // falls through to it when it does not — a compile-time decision read as a
    // bool, which is the only way to assert the *absence* of an impl.
    mod default_probe {
        use core::marker::PhantomData;

        pub(super) struct Probe<T>(pub(super) PhantomData<T>);

        pub(super) trait NotDefault {
            fn has_default(&self) -> bool {
                false
            }
        }

        impl<T> NotDefault for Probe<T> {}

        impl<T: Default> Probe<T> {
            #[allow(clippy::unused_self)]
            pub(super) fn has_default(&self) -> bool {
                true
            }
        }
    }

    #[test]
    fn retry_has_no_default() {
        use core::marker::PhantomData;
        use default_probe::{NotDefault as _, Probe};

        // Positive control, so this cannot pass on a broken probe.
        assert!(
            Probe::<u32>(PhantomData).has_default(),
            "probe is broken: u32 has a Default"
        );
        assert!(
            !Probe::<Retry>(PhantomData).has_default(),
            "`Retry` has a default, so the bound is a hidden number again"
        );
    }

    #[test]
    fn once_is_one_attempt_and_attempts_is_what_it_says() {
        assert_eq!(Retry::once().limit(), 1);
        assert_eq!(
            Retry::attempts(NonZeroU32::new(7).expect("7 is not zero")).limit(),
            7
        );
    }

    // `call_sites_use_the_const_spelling_of_retry_attempts` moved to
    // `tests/retry_spelling.rs` at the `0.2.0` pass. It reads two of the
    // workspace's example crates, and `include_str!` from a file under `src/`
    // reaches outside this package — which ships, and which no `exclude` can
    // reach because the file is the library. The test is unchanged; only its
    // home is, and its new one is excluded from the `.crate`.

    /// A store error, so the chain below ends somewhere concrete.
    #[derive(Debug, PartialEq, Eq)]
    struct Disk;

    impl core::fmt::Display for Disk {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.write_str("the disk is full")
        }
    }

    impl core::error::Error for Disk {}

    #[test]
    fn store_read_failure_chains_to_source() {
        let err: super::CommandError<Disk, Disk> = super::CommandError::Read(Disk);

        let source = core::error::Error::source(&err).expect("a typed source");
        assert!(
            source.downcast_ref::<Disk>().is_some(),
            "the store's own error did not survive: {source}"
        );
        assert!(err.to_string().contains("reading the decision model"));
    }

    #[test]
    fn decode_failure_names_its_position() {
        let position = SequencePosition::new(12).expect("12 is not zero");
        let err: super::CommandError<Disk, Disk> = super::CommandError::Decode {
            position,
            source: CodecError::UnknownTag {
                tag: "protobuf".into(),
            },
        };

        assert!(
            err.to_string().contains("12"),
            "the message does not name which event: {err}"
        );
        let source = core::error::Error::source(&err).expect("a typed source");
        assert!(source.downcast_ref::<CodecError>().is_some());
    }

    #[test]
    fn encode_failure_names_its_event_type() {
        let err: super::CommandError<Disk, Disk> = super::CommandError::Encode {
            event_type: EventType::from_static("SeatTaken"),
            source: CodecError::UnknownTag {
                tag: "protobuf".into(),
            },
        };

        assert!(
            err.to_string().contains("SeatTaken"),
            "the message does not name the event type: {err}"
        );
        let source = core::error::Error::source(&err).expect("a typed source");
        assert!(source.downcast_ref::<CodecError>().is_some());
    }
}
