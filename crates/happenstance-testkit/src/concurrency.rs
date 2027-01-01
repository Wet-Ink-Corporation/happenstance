//! The parallel half of the suite: contenders on real threads, racing for the
//! same consistency boundary.
//!
//! # It is additive. It retires nothing.
//!
//! The plan this module was written from said it would retire
//! [`racing_conditional_appends_elect_one_winner`](crate::rules::racing_conditional_appends_elect_one_winner).
//! **It does not**, and the reversal is on the record rather than in a commit
//! message: `SPECIFICATION.md` §7.4 now claims that rule for ES-25, because its
//! content is the *iff* seen as two decisions taken from one snapshot, and two
//! of the three registered mutants it rejects are shapes ES-25's own `Rejects:`
//! paragraph names by hand. Three dispositions were written this phase and all
//! three were reversed — every one of them by compiling a store rather than by
//! reading a rule, which is the method §6.1 forbids for adapters and which turns
//! out to be no more reliable when it is a rule being judged.
//!
//! So the two live side by side and they answer different questions. The
//! sequential rule fixes the *semantics* a race must have: which of two
//! decisions taken from one snapshot is allowed to land. It cannot distinguish
//! an atomic check-and-write from a probe followed by an insert, because with
//! one caller at a time there is no second caller to fit between the two halves.
//! This family supplies the second caller.
//!
//! # There is no timeout, and CF-33 is why
//!
//! The runbook's work item asked for one more assertion than is written here:
//! *every task terminates within a timeout*. It is deliberately absent.
//!
//! **CF-33 is `[FROZEN]`** — no conformance rule may read a clock, measure
//! elapsed time, or assert on an operation count — and its own `Rejects:`
//! paragraph makes exactly the argument that applies to a watchdog on a racing
//! rule: a wall-clock deadline passes on the author's machine, fails on a loaded
//! CI runner, fails under a debug build, and makes the suite's verdict a
//! property of the hardware. A flaky conformance suite is worse than no
//! conformance suite, because it teaches adapter authors to re-run until green.
//! A watchdog is the most tempting clock in the whole suite precisely because it
//! looks like a safety feature rather than an assertion.
//!
//! Liveness rests on the CI job timeout instead. That is a worse *message* — a
//! hung job names no rule — and it is the trade CF-33 already made twice, at
//! `harness.rs`'s "there is deliberately no watchdog" and at ES-10's note that a
//! store which cannot answer hangs rather than failing. The runbook item has
//! been amended to record it, so the next reader does not re-add it.
//!
//! # Why the contenders are OS threads and not tasks
//!
//! A rule body cannot call `tokio::spawn`. The testkit has no runtime
//! dependency and must not acquire one: CF-20 and CF-23 exist so that the suite
//! runs on `wasm32` and under a caller-supplied harness, and a `tokio` in
//! `[dependencies]` here would end both. The runtime is the *harness's* choice,
//! and the harness is the emitter.
//!
//! [`std::thread::scope`] needs nothing from anybody. Each contender gets its
//! own thread and drives its own future with [`block_on`](crate::block_on), the
//! same park-loop the runtime-free emitter uses. That is strictly more hostile
//! than a work-stealing runtime, because preemption is the operating system's
//! and does not wait for a suspension point the store may not have — which
//! matters most for the in-memory stores whose `append` bodies contain no
//! `.await` at all.
//!
//! **The limitation this buys, named now rather than discovered at phase 10.**
//! A contender drives its future to completion on a bare thread, outside any
//! ambient reactor. A store whose futures need one — `sqlx` is the case in this
//! workspace — cannot be driven that way, and phase 10's adapter will need the
//! *spawn* to become a parameter the harness supplies, exactly as the emitter
//! already is. Nothing here is designed against that; it is simply not designed
//! for it either, because no such adapter exists yet and a seam whose only
//! implementor is imaginary is a guess.
//!
//! # The bound, and what the compiler said about each part of it
//!
//! ```text
//! F: Fixture, F::Store: EventStore + Send
//! ```
//!
//! `SPECIFICATION.md` CF-22 predicts `S: SendEventStore + Send + Sync + 'static`
//! and an `Arc<S>`. **Three of those four turned out not to be needed**, and the
//! method for finding out is `memory.rs`'s `spawns_from_generic`: remove each
//! bound in turn and ask the compiler, rather than writing down the bound that
//! sounds right.
//!
//! * **`Send` — REQUIRED, and it is the whole of what makes this family opt-in.**
//!   A contender's *handle* is moved onto its thread. Remove it and
//!   `Scope::spawn` reports its bound unsatisfied. A `!Send` adapter — the
//!   Cloudflare Durable Object is the workspace's — is excluded here and must be,
//!   which is the property ADR-0001 exists to keep optional.
//! * **`SendEventStore` — NOT REQUIRED, which is the finding.** CF-22 predicts
//!   it, the runbook's work item specifies it, and the first draft of this module
//!   was written with it. Replacing it with `EventStore + Send` compiles, every
//!   rule unchanged. The reason is worth stating because it is the same
//!   observation ADR-0001 is built on, seen from the other side: **a future only
//!   needs to be `Send` if it crosses a thread boundary, and here it does not.**
//!   The handle crosses; the future is created *on* the contender's thread by
//!   `block_on` and driven to completion there. `tokio::spawn` would need the
//!   future, because it hands a future to a runtime that may move it — which is
//!   exactly where CF-22's prediction comes from, and it is a property of the
//!   *spawner* rather than of the port.
//!
//!   So this module binds the weaker flavour, as CLAUDE.md's fourth constraint
//!   asks: the exception it grants is a rule that *genuinely* needs `Send`, and
//!   measurement says this one does not. Nothing is lost in practice —
//!   `trait_variant` emits `pub trait SendEventStore: Send`, so every adapter
//!   implementing the `Send` flavour satisfies `EventStore + Send` already, and
//!   the weaker bound additionally admits a store whose handle is `Send` while
//!   its futures are not.
//! * **`Sync` — NOT REQUIRED, because each contender owns its handle.** A handle
//!   is moved into its thread rather than shared by reference, so the obligation
//!   is `F::Store: Send` and never `&F::Store: Send`. It was measured firing when
//!   that discipline slipped: capturing the reader's handle by reference in
//!   `observe_while_writing` gives *`<F as Fixture>::Store` cannot be shared
//!   between threads safely*, and the fix is a `move` closure rather than a
//!   bound. The `Arc<S>` shape CF-22 predicts is what a *task*-based harness
//!   needs; N handles onto one store is the more faithful model of contention
//!   anyway, because that is what a connection pool hands out.
//! * **`'static` — NOT REQUIRED, and this is what scoped threads are for.**
//!   [`std::thread::scope`] guarantees every thread has joined before it returns,
//!   so a contender may borrow from the rule's own frame. `tokio::spawn` cannot
//!   promise that, which is again the spawner rather than the port. Every rule
//!   below relies on it: the condition, the events and the query are built once
//!   on the rule's stack and borrowed by all eight contenders.
//!
//! **The direction this can move is the safe one.** Should phase 10 need the
//! contenders to become tasks on a harness-supplied runtime, the bound tightens
//! to something like CF-22's prediction, and tightening a bound breaks
//! invocations. It is recorded here rather than hedged against: nothing is
//! published, the workspace's every native adapter implements `SendEventStore`
//! and so satisfies either bound, and a bound written for a spawner nobody has
//! yet is a guess with a `where` clause.
//!
//! One bound the port does **not** carry turns out to shape every rule here.
//! `EventStore::Error` has no `Send` bound (ES-6 is deferred), so a
//! `Result<SequencePosition, AppendError<S::Error>>` cannot be returned from a
//! contender's thread. Each contender therefore collapses its result to
//! an `Attempt`, which is `Send` by construction. This is the same wall
//! `spawns_from_generic` hit and solved the same way — it collapses to a
//! `usize` — and it is the line that relaxes if ES-6 is ever settled.
//!
//! # A busy refusal is an answer, and each rule has a floor under it
//!
//! Until ADR-0077 every rule here read any answer other than a commit or a
//! violated condition as a failure. That made a store that was merely
//! contended, one that timed out on a lock or ran out of serialisation
//! retries, look exactly like a broken one. ES-43 gave that refusal a channel
//! of its own, [`AppendError::Busy`], which promises that nothing was written.
//! So every rule now reads each contender **per error**. A commit is a win,
//! `ConditionViolated` is a loss where a condition exists, and `Busy` is
//! neither. Anything else, `Store` included, still fails the rule.
//!
//! What stops that from being a tolerance is that each rule's **floor is
//! structural**, not a fraction. At least one contender commits, because a store
//! where everybody is busy has made no progress. A boundary with no winner has
//! rejected nobody, because a violation needs a matching event to have landed.
//! Every committed batch is in the store, and nothing else is. None of those
//! reads a clock or counts operations, so CF-33 has nothing to object to. And
//! none says what share of contenders may be busy, which is what CF-34's
//! `Rejects:` forbids. The half ES-43 adds, that a `Busy` answer left
//! nothing behind, is
//! [`a_busy_append_left_nothing_behind`](rules::a_busy_append_left_nothing_behind)'s,
//! and `BusyAfterWriteStore` in the proof artefact is the store it rejects.
//!
//! # This family carries its own enumeration and its own emitter
//!
//! CF-22 requires one enumeration per rule *family*.
//! [`for_each_concurrency_rule!`](crate::for_each_concurrency_rule) is this
//! one's, beside the rules it names, for the reason `model.rs` gives: `cargo
//! xtask spec-trace` scans `suite.rs` for `pub async fn`, and a rule written
//! there needs a clause of its own.
//!
//! **Fewer wrappers make sense here than in the store families, and that is not
//! a weakening of CF-23.** The emitter is still a *parameter*; what narrows is
//! the set a racing family can be driven by — `#[wasm_bindgen_test]` has no
//! candidate, because this module does not exist on `wasm32`.
//!
//! | Emitter | Wrapper | Adapter needs |
//! |---|---|---|
//! | `emit_concurrency_tokio` (default) | `#[tokio::test(flavor = "multi_thread")]` | `tokio` with `macros`, `rt-multi-thread` |
//! | `emit_concurrency_blocking` | `#[test]` + `block_on` | **nothing** |
//!
//! **The table is the count**, in the crate root's shape and for its reason:
//! this paragraph opened with a number that was wrong for as long as its second
//! row has existed. `the_concurrency_page_lists_every_emitter_it_ships` holds
//! these rows to this file's `macro_rules!` definitions and refuses a spelled
//! count here; neither name is a link, because that check reads each cell as a
//! bare code span. The default
//! is `multi_thread` although the parallelism is in [`std::thread::scope`],
//! because an adapter's futures may need a multi-threaded reactor even when the
//! contention does not — and the blocking emitter races exactly as hard, which
//! makes it the honest default for an adapter with **no runtime at all**.

use happenstance_core::{
    AppendError, Event, EventStore, Query, ReadOptions, SequencePosition, SequencedEvent, collect,
};

use crate::Fixture;

/// A [`Fixture`] whose handles can cross a thread boundary.
///
/// # Why the macro needs a name for this and the other two families do not
///
/// `event_store_conformance!` hoists its fixture expression behind
/// `async fn __conformance_fixture() -> impl Fixture`, so that an emitter never
/// has to name the fixture *type* — which it could not, having been handed an
/// expression. The opaque return type carries exactly the bounds written on it
/// and nothing else, so `impl Fixture` tells a caller nothing about
/// `<F as Fixture>::Store` beyond `EventStore`. That is enough for two families
/// and one short of enough for this one: the store also has to be `Send`, and
/// the compiler reports that unsatisfied at every one of the ten call sites the
/// two emitters expand to.
///
/// The fix is a trait whose *supertrait bound* carries the extra obligation, so
/// that `impl ConcurrentFixture` elaborates to both facts. The blanket
/// implementation means no adapter ever writes it: any fixture whose handle can
/// be moved to another thread already is one.
///
/// It is written `Fixture<Store: Send>` rather than
/// `Fixture where Self::Store: Send`, and the difference is not cosmetic — an
/// associated-type bound in the supertrait position is elaborated for users of
/// the opaque type, and a `where` clause on the trait is not.
pub trait ConcurrentFixture: Fixture<Store: Send> {}

impl<F> ConcurrentFixture for F
where
    F: Fixture,
    F::Store: Send,
{
}

/// How many contenders a racing rule starts.
///
/// Public because it is the number an adapter author has to size a connection
/// pool against: a fixture whose pool is smaller than this deadlocks rather than
/// failing, and the suite has no way to tell them apart (CF-33 — there is no
/// watchdog).
///
/// **It is not a tuning knob.** The rules assert *set* properties — exactly one
/// winner, k boundaries admit exactly k, all positions distinct — and every one
/// of them holds at any size above one. Moving this number therefore changes how
/// hard the operating system is asked to interleave, and nothing else. That is
/// what makes it movable at all, and it is also why moving it "to see" is the
/// wrong move: the cost is real and lands somewhere else.
///
/// # Why sixty-four, and what it costs
///
/// It was **eight** for two phases, on the argument that two threads on a
/// multi-core host frequently do not overlap and eight is enough that the
/// operating system has to preempt somewhere. That argument is still true and it
/// is not the reason this number is now 64. Two of the repository's stated proof
/// artefacts read *64 contenders* (`RUNBOOK.md:159`, `:4217-4218`), so an
/// evaluator reading the plan and an adapter author reading this line were told
/// different things — a discrepancy that had been carried for three phases, and
/// the third option, leaving it, is the one that rots.
///
/// ADR-0022 §12 measured the raise against the first file-backed adapter rather
/// than arguing it: sixty-four `rusqlite::Connection`s on one file opened on
/// every one of thirty races with no file-descriptor or connection ceiling
/// reached, exactly one winner per race at both counts, and `busy = 0` and
/// `failed = 0` throughout. **The cost is wall time and it is one order of
/// magnitude** — roughly 10x to 20x per race — which for what was then a
/// five-rule family is the difference between a fraction of a second and a
/// handful of seconds per adapter per CI run.
///
/// The cost is also **workspace-wide**, and that is the part worth stating here
/// rather than in a commit message: this constant is what
/// `crates/happenstance-testkit/tests/memory_concurrency_conformance.rs`, the
/// racing stores behind
/// `mutation_coverage::the_concurrency_rules_reject_exactly_what_they_claim`,
/// and every future fixture in any adapter crate run at. A fixture whose backing
/// store cannot open sixty-five handles onto one medium now deadlocks where it
/// used to pass — which is precisely what the first paragraph says this number
/// is for.
pub const CONTENDERS: usize = 64;

/// What one contender's `append` produced, collapsed to something `Send`.
///
/// The collapse is forced rather than stylistic. `EventStore::Error` carries no
/// `Send` bound — ES-6 is deferred — so `Result<_, AppendError<S::Error>>`
/// cannot leave the thread that produced it. The error is rendered to a `String`
/// inside the contender, which is the only place it is still allowed to exist.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Attempt {
    /// The append landed, at this position.
    Committed(SequencePosition),
    /// The store reported `ConditionViolated`, which is the DCB retry signal.
    Rejected,
    /// The store refused the append as `Busy`: a transient refusal that, by
    /// ES-43, wrote nothing. A legitimate answer under contention, and never a
    /// commit, so every rule's floor counts it as neither a win nor a failure.
    Busy,
    /// Anything else: a store error, or an empty batch the rule did not send.
    Failed(String),
}

impl Attempt {
    /// Collapses one contender's result, discarding everything that is not
    /// `Send`.
    fn of<E: core::fmt::Display>(result: Result<SequencePosition, AppendError<E>>) -> Self {
        match result {
            Ok(position) => Self::Committed(position),
            Err(AppendError::ConditionViolated(_)) => Self::Rejected,
            Err(AppendError::Busy(_)) => Self::Busy,
            Err(other) => Self::Failed(format!("{other}")),
        }
    }

    /// The position, if this attempt committed.
    const fn position(&self) -> Option<SequencePosition> {
        match self {
            Self::Committed(position) => Some(*position),
            _ => None,
        }
    }

    /// Whether the store refused this attempt as `Busy`.
    const fn is_busy(&self) -> bool {
        matches!(self, Self::Busy)
    }

    /// Whether this attempt is anything an **unconditional** append may answer
    /// under contention: a commit, or a `Busy` refusal (ES-43). A violated
    /// condition is not on the list, because there was no condition to
    /// violate.
    const fn is_unconditional_outcome(&self) -> bool {
        matches!(self, Self::Committed(_) | Self::Busy)
    }
}

/// Runs one closure per contender, each on its own thread, and collects what
/// each returned.
///
/// Each contender is handed its handle **by value**, which is what keeps `Sync`
/// off the bound: a moved handle needs `F::Store: Send`, a shared one would need
/// `&F::Store: Send` and therefore `F::Store: Sync`.
///
/// A contender that panics is re-raised on this thread with
/// [`std::panic::resume_unwind`] rather than being reported as a value. That is
/// deliberate: the panic keeps its original payload, so the proof artefact's
/// panic hook still sees the message it would have seen, and a store that falls
/// over is not silently counted as a contender that lost.
///
/// # The starting gate is load-bearing, and it is not a sleep
///
/// Spawning N threads in a loop does not start them together. It was measured
/// not doing so: without the [`Barrier`](std::sync::Barrier) below, the first
/// contenders finished before the last were spawned, a store whose defect needs
/// an overlap was joined by *pairs* rather than by everybody, and the rule it is
/// supposed to fail passed about half the time. A conformance rule that finds a
/// defect on half its runs is a rule that will be re-run until it is green.
///
/// A barrier is the right instrument for that and a `sleep` is not: it
/// synchronises on the other threads rather than on a wall clock, so it is
/// exact on a sixteen-core host and on a loaded single-core runner alike, and
/// there is nothing in it for CF-33 to object to. It cannot deadlock: its party
/// is the threads [`std::thread::scope`] spawns. No handle outside `stores` may
/// be live and idle meanwhile; the proof artefact's racers wait for every one.
fn race<S, T, B>(stores: Vec<S>, body: B) -> Vec<T>
where
    S: Send,
    T: Send,
    B: Fn(usize, S) -> T + Sync,
{
    let gate = std::sync::Barrier::new(stores.len());

    std::thread::scope(|scope| {
        let running: Vec<_> = stores
            .into_iter()
            .enumerate()
            .map(|(index, store)| {
                let body = &body;
                let gate = &gate;
                scope.spawn(move || {
                    gate.wait();
                    body(index, store)
                })
            })
            .collect();

        running
            .into_iter()
            .map(|thread| match thread.join() {
                Ok(value) => value,
                Err(payload) => std::panic::resume_unwind(payload),
            })
            .collect()
    })
}

/// The rules of the concurrency family.
///
/// Each has the same shape as an event-store rule — `async fn(open) ->
/// RuleOutcome` — and differs only in the bound on `F::Store`. None of them is
/// capability-gated: a fixture that cannot hand out [`CONTENDERS`] handles onto
/// one store already fails CF-16's MUST in the event-store family.
///
/// Every one of them reads back what its contenders wrote, so each settles the
/// frontier after the contenders have joined and before its observer reads
/// (CF-42). That is the one way any of them returns
/// [`RuleOutcome::Skipped`](crate::RuleOutcome::Skipped): under
/// `READ_YOUR_OWN_WRITES`, for a fixture that declines it and cannot settle.
pub mod rules {
    // Every rule panics on failure — that is what a test does, and a `# Panics`
    // section on each of them would say "panics when the adapter is
    // non-conformant" six times over.
    #![allow(clippy::missing_panics_doc)]

    use core::sync::atomic::{AtomicBool, Ordering};

    use happenstance_core::{
        AppendCondition, Event, EventStore, Query, ReadOptions, SequencePosition, SequencedEvent,
    };

    use super::{Attempt, CONTENDERS, append_ok, connect_many, race, read_ok, sorted_positions};
    use crate::fixtures::{
        condition, condition_after, event, query_of, query_of_types, tagged_event,
    };
    use crate::settle::settle;
    use crate::{Fixture, RuleOutcome};

    /// Of `CONTENDERS` handlers that decided from one snapshot, exactly one
    /// commits.
    ///
    /// This is
    /// [`racing_conditional_appends_elect_one_winner`](crate::rules::racing_conditional_appends_elect_one_winner)'s
    /// question asked of a store that is genuinely contended rather than called
    /// twice in a row, and the difference is the whole reason this family
    /// exists. The sequential rule cannot separate an atomic check-and-write
    /// from a probe followed by an insert, because with one caller at a time the
    /// probe and the insert are adjacent and nothing can get between them.
    /// `RacingProbeStore` in the proof artefact is that store: it probes, opens
    /// a window, then inserts, and every sequential rule in the suite passes it.
    ///
    /// The condition is `after: boundary` with the boundary taken from a real
    /// setup append rather than written as a number (CF-6), and its query is
    /// tagged rather than type-only for
    /// [`two_handles_observe_each_others_appends`](crate::rules::two_handles_observe_each_others_appends)'s
    /// reason: the tag join is the first thing an adapter drops from a probe,
    /// and a type-only condition returns the identical verdict here while
    /// testing strictly less.
    pub async fn exactly_one_of_n_contenders_commits<F>(open: impl AsyncFn() -> F) -> RuleOutcome
    where
        F: Fixture,
        F::Store: EventStore + Send,
    {
        let fixture = open().await;
        let boundary = {
            let setup = fixture.connect().await;
            append_ok(&setup, &[event("CourseDefined")]).await
        };

        let query = query_of(&["StudentSubscribed"], &[("course", "c1")]);
        let guard = condition_after(query.clone(), boundary.get());
        let subscribe = tagged_event("StudentSubscribed", &[("course", "c1")]);

        let stores = connect_many(&fixture, CONTENDERS).await;
        let attempts = race(stores, |_, store| {
            crate::block_on(async {
                Attempt::of(
                    store
                        .append(core::slice::from_ref(&subscribe), Some(&guard))
                        .await,
                )
            })
        });

        let failures: Vec<&Attempt> = attempts
            .iter()
            .filter(|attempt| matches!(attempt, Attempt::Failed(_)))
            .collect();
        assert!(
            failures.is_empty(),
            "a contender must commit, be told `ConditionViolated`, or be refused \
             as `Busy` (ES-43); anything else is a store failure under \
             contention rather than a signal a caller can act on. Got \
             {failures:?}"
        );

        let committed: Vec<SequencePosition> =
            attempts.iter().filter_map(Attempt::position).collect();
        // Two assertions rather than one `assert_eq!(committed.len(), 1)`, for
        // `k_disjoint_boundaries_never_conflict`'s reason: too many
        // winners and none at all are opposite defects, and the proof artefact
        // pins a different store to each.
        assert!(
            committed.len() <= 1,
            "at most one of {CONTENDERS} handlers that decided from the same \
             snapshot may commit — more than one means the consistency boundary \
             is not enforced under contention. Attempts: {attempts:?}"
        );
        assert!(
            !committed.is_empty(),
            "no contender committed, out of {CONTENDERS}. Neither answer the \
             rest were given is possible without a winner: `ConditionViolated` \
             needs a matching event to have landed, and a store that answers \
             `Busy` to every contender has made no progress. Either the store \
             rejected a decision nothing had invalidated, or it wrote a batch \
             and told its caller otherwise. Attempts: {attempts:?}"
        );

        // After every contender has joined, so no append is still in flight.
        // The losers' absence is in the count below, so this is what keeps a
        // losing row the store wrote anyway from hiding above a frontier.
        settle!(fixture);
        let observer = fixture.connect().await;
        let landed = read_ok(&observer, &query, ReadOptions::new()).await;
        assert_eq!(
            sorted_positions(&landed),
            committed,
            "the store must hold exactly the one batch it acknowledged, at the \
             position it told the winner"
        );

        RuleOutcome::Ran
    }

    /// Contenders on *different* consistency boundaries do not conflict.
    ///
    /// `BOUNDARIES` disjoint queries, `PER_BOUNDARY` contenders each, all
    /// racing at once: against a store that refuses nobody, every boundary
    /// elects exactly one winner, so exactly `BOUNDARIES` batches land. A
    /// `Busy` refusal loosens that to at most one; see the last section.
    ///
    /// # Why this is the shape of the runbook's "K seats" and not its letter
    ///
    /// The work item asks for K seats and exactly K commits — a capacity
    /// boundary, N contenders competing for K places. That formulation needs a
    /// **retry loop**: a contender that loses re-reads and tries again until the
    /// seats are full, and the loop needs a budget or it is a livelock waiting
    /// to happen. A budget is an operation count, and asserting a rule fails
    /// when the budget is exhausted is asserting on an operation count, which
    /// CF-33 `[FROZEN]` forbids for the same anti-flake reason it forbids
    /// clocks.
    ///
    /// K disjoint boundaries buy the same *arithmetic* — exactly K commits out
    /// of N attempts — with one attempt each and no loop, and they reject a
    /// defect the capacity form cannot see at all: an adapter whose concurrency
    /// control is coarser than its condition. A Postgres store under
    /// `SERIALIZABLE` that maps `40001 serialization_failure` onto
    /// `AppendError::ConditionViolated` is conformant on every sequential rule —
    /// a sequential writer never serialisation-fails — and reports contention
    /// between two commands that share nothing. `SpuriousConflictStore` in the
    /// proof artefact is that adapter.
    ///
    /// The false-negative direction is checked in the same breath: a store that
    /// let two contenders onto one boundary fails the per-boundary count.
    ///
    /// # What the name promises
    ///
    /// Since ADR-0077 the rule holds *at most* one winner per boundary and
    /// *at least* one across all of them, not exactly `BOUNDARIES`. A contender
    /// refused as [`AppendError::Busy`](happenstance_core::AppendError::Busy)
    /// is neither a win nor a loss, so a
    /// boundary whose every contender was busy passes with no winner — and a
    /// store that refuses disjoint contenders as `Busy`, a global lock or an
    /// SSI false positive included, passes the rule. ES-43 admits that, and
    /// live PostgreSQL does it. What the rule rejects is a *conflict*:
    /// `ConditionViolated` on a boundary nothing had committed to, which is
    /// `SpuriousConflictStore` and `GlobalVersionStore`. Independence is a
    /// promise about conflict, not liveness — `Busy` wrote nothing and the
    /// typed loop retries it — which the owner decided at phase 17, and the
    /// rule was renamed from `k_disjoint_boundaries_admit_exactly_k_commits`
    /// to say so.
    pub async fn k_disjoint_boundaries_never_conflict<F>(open: impl AsyncFn() -> F) -> RuleOutcome
    where
        F: Fixture,
        F::Store: EventStore + Send,
    {
        /// Distinct consistency boundaries, each with its own query.
        const BOUNDARIES: usize = 4;
        /// Contenders per boundary. Two would do; three leaves a loser behind
        /// every winner even if one contender is descheduled for the whole run.
        const PER_BOUNDARY: usize = 3;

        let fixture = open().await;
        let courses: Vec<String> = (0..BOUNDARIES).map(|index| format!("c{index}")).collect();

        let boundary = {
            let setup = fixture.connect().await;
            let defined: Vec<_> = courses
                .iter()
                .map(|course| tagged_event("CourseDefined", &[("course", course.as_str())]))
                .collect();
            append_ok(&setup, &defined).await
        };

        // Built once, on this frame, and borrowed by every contender — which is
        // what `std::thread::scope` allows and `tokio::spawn` would not.
        let queries: Vec<Query> = courses
            .iter()
            .map(|course| query_of(&["StudentSubscribed"], &[("course", course.as_str())]))
            .collect();
        let guards: Vec<_> = queries
            .iter()
            .map(|query| condition_after(query.clone(), boundary.get()))
            .collect();
        let subscribes: Vec<_> = courses
            .iter()
            .map(|course| tagged_event("StudentSubscribed", &[("course", course.as_str())]))
            .collect();

        let stores = connect_many(&fixture, BOUNDARIES * PER_BOUNDARY).await;
        let attempts = race(stores, |index, store| {
            let seat = index % BOUNDARIES;
            crate::block_on(async {
                Attempt::of(
                    store
                        .append(
                            core::slice::from_ref(&subscribes[seat]),
                            Some(&guards[seat]),
                        )
                        .await,
                )
            })
        });

        let failures: Vec<&Attempt> = attempts
            .iter()
            .filter(|attempt| matches!(attempt, Attempt::Failed(_)))
            .collect();
        assert!(
            failures.is_empty(),
            "a contender must commit, be told `ConditionViolated`, or be refused \
             as `Busy` (ES-43). Got {failures:?}"
        );
        assert!(
            attempts.iter().any(|attempt| attempt.position().is_some()),
            "no contender committed on any of {BOUNDARIES} boundaries, so the \
             store made no progress at all. All attempts: {attempts:?}"
        );

        settle!(fixture);
        let observer = fixture.connect().await;
        for (seat, query) in queries.iter().enumerate() {
            // Winners and rejections on this boundary, counted in one pass.
            let (won, rejected) = attempts
                .iter()
                .enumerate()
                .filter(|(index, _)| index % BOUNDARIES == seat)
                .fold(
                    (0_usize, 0_usize),
                    |(won, rejected), (_, attempt)| match attempt {
                        Attempt::Committed(_) => (won + 1, rejected),
                        Attempt::Rejected => (won, rejected + 1),
                        Attempt::Busy | Attempt::Failed(_) => (won, rejected),
                    },
                );
            // Two assertions rather than one `assert_eq!(won, 1)`, and the
            // split is what makes the two failures nameable. Zero winners and
            // two winners are opposite defects — an over-broad conflict check
            // and an under-enforced condition — and a single message describing
            // both is a message that identifies neither. The proof artefact
            // pins each store to the one it is supposed to trip, which it could
            // not do while they shared a string.
            //
            // The floor is per boundary and structural: a boundary may end with
            // no winner only if every contender on it was refused as `Busy`,
            // which wrote nothing (ES-43). A `ConditionViolated` needs a
            // matching event above the boundary, and only this boundary's own
            // winner could have written one.
            assert!(
                won > 0 || rejected == 0,
                "boundary {seat} of {BOUNDARIES} elected no winner out of \
                 {PER_BOUNDARY} contenders, and told {rejected} of them \
                 `ConditionViolated`. Nothing on it had committed, and nothing \
                 else could have invalidated them: their conditions name a \
                 query no other boundary writes to. A store that answers \
                 `ConditionViolated` here is reporting a conflict between \
                 commands that share nothing — a global version check, or a \
                 serialisation failure mapped onto the DCB retry signal — or it \
                 wrote this boundary's batch and told its caller otherwise. All \
                 attempts: {attempts:?}"
            );
            assert!(
                won <= 1,
                "boundary {seat} of {BOUNDARIES} must elect at most one winner \
                 out of {PER_BOUNDARY} contenders, and elected {won}. All of \
                 them decided from the same snapshot and all of them named the \
                 same query, so the condition did not hold under contention. \
                 All attempts: {attempts:?}"
            );

            let landed = read_ok(&observer, query, ReadOptions::new()).await;
            assert_eq!(
                landed.len(),
                won,
                "and boundary {seat} must hold exactly the batch it \
                 acknowledged, and nothing when every contender on it was \
                 refused as `Busy`"
            );
        }

        RuleOutcome::Ran
    }

    /// Concurrent unconditional appends never share a position.
    ///
    /// [`positions_are_unique`](crate::rules::positions_are_unique) reads a
    /// quiescent store back after a single sequential writer, so it measures
    /// *assignment* and says nothing about assignment under contention. The
    /// defect it cannot see is a store that reads its head, suspends, and then
    /// allocates from the value it read — the in-process form of `SELECT
    /// max(position)` outside the transaction that will use it, and the shape
    /// `RacingSequenceStore` models.
    ///
    /// The batch is two events rather than one on purpose: a store that binds
    /// one position for a whole multi-row insert is invisible to a
    /// singleton-only writer, which is what `SharedBatchPositionStore` taught
    /// the sequential rules at stage 3.
    pub async fn positions_are_unique_under_concurrent_appends<F>(
        open: impl AsyncFn() -> F,
    ) -> RuleOutcome
    where
        F: Fixture,
        F::Store: EventStore + Send,
    {
        /// Events per contender.
        const BATCH: usize = 2;

        let fixture = open().await;
        let batch = [event("Appended"), event("Appended")];

        let stores = connect_many(&fixture, CONTENDERS).await;
        let attempts = race(stores, |_, store| {
            crate::block_on(async { Attempt::of(store.append(&batch, None).await) })
        });

        let unexpected: Vec<&Attempt> = attempts
            .iter()
            .filter(|attempt| !attempt.is_unconditional_outcome())
            .collect();
        assert!(
            unexpected.is_empty(),
            "an unconditional append has nothing to be rejected by, so every \
             contender must commit or be refused as `Busy` (ES-43). Got \
             {unexpected:?}"
        );
        let committed: Vec<SequencePosition> =
            attempts.iter().filter_map(Attempt::position).collect();
        assert!(
            !committed.is_empty(),
            "no contender committed, out of {CONTENDERS}: every one was refused \
             as `Busy`, and a store that makes no progress under contention has \
             not shown it can assign a position at all. Attempts: {attempts:?}"
        );

        // Nothing here asserts that the *returned* positions are distinct, and
        // the omission is deliberate rather than an oversight. It was written,
        // it failed `GlobalHeadStore`, and it was removed on that evidence: a
        // store which commits correctly and then answers with the table's head
        // hands two callers the same number without ever having assigned it
        // twice. That defect is
        // [`append_returns_the_callers_own_last_position`]'s, and asserting it
        // here would give one defect two rules to fail and leave a reader of
        // this rule's message — "the sequence was read across a suspension" —
        // looking for a bug in the wrong half of the store.
        settle!(fixture);
        let observer = fixture.connect().await;
        let all = read_ok(&observer, &Query::all(), ReadOptions::new()).await;
        assert_eq!(
            all.len(),
            committed.len() * BATCH,
            "the store must hold every event of every committed batch and \
             nothing more: {} of {CONTENDERS} contenders committed a batch of \
             {BATCH}, and a `Busy` refusal wrote nothing (ES-43)",
            committed.len()
        );

        let mut positions = sorted_positions(&all);
        let total = positions.len();
        positions.dedup();
        assert_eq!(
            positions.len(),
            total,
            "no two events anywhere in the store may share a position"
        );

        RuleOutcome::Ran
    }

    /// `append` returns the caller's **own** last position, not the store's
    /// head.
    ///
    /// Sequentially the two are the same value, which is why no rule in the
    /// event-store family can tell them apart: a single writer's last event
    /// *is* the head. Under contention they diverge, and the divergence is a
    /// real adapter shape — `INSERT …; SELECT max(position) FROM events` instead
    /// of `INSERT … RETURNING position`, which is what an adapter writes when
    /// its driver does not support `RETURNING` on a multi-row insert.
    ///
    /// The consequence is not cosmetic. A caller checkpoints a projection or
    /// builds the next `AppendCondition::after` from this value, so a head
    /// borrowed from somebody else's transaction silently skips every event
    /// between the caller's own last one and it.
    pub async fn append_returns_the_callers_own_last_position<F>(
        open: impl AsyncFn() -> F,
    ) -> RuleOutcome
    where
        F: Fixture,
        F::Store: EventStore + Send,
    {
        /// Events per contender. Must be at least two, or "the caller's last"
        /// and "the caller's only" are the same event.
        const BATCH: usize = 2;

        let fixture = open().await;
        let writers: Vec<String> = (0..CONTENDERS).map(|index| format!("w{index}")).collect();
        let batches: Vec<Vec<_>> = writers
            .iter()
            .map(|writer| {
                (0..BATCH)
                    .map(|_| tagged_event("Written", &[("writer", writer.as_str())]))
                    .collect()
            })
            .collect();

        let stores = connect_many(&fixture, CONTENDERS).await;
        let attempts = race(stores, |index, store| {
            crate::block_on(async { Attempt::of(store.append(&batches[index], None).await) })
        });

        assert!(
            attempts.iter().any(|attempt| attempt.position().is_some()),
            "no contender committed, out of {CONTENDERS}, so there is no \
             returned position to check. Attempts: {attempts:?}"
        );

        settle!(fixture);
        let observer = fixture.connect().await;
        for (index, writer) in writers.iter().enumerate() {
            let returned = match &attempts[index] {
                Attempt::Committed(returned) => *returned,
                // Told nothing, so there is no returned position to check. What
                // a busy contender left behind is
                // `a_busy_append_left_nothing_behind`'s question, and it reads
                // the tag this rule would have read.
                Attempt::Busy => continue,
                other => panic!(
                    "contender {index} did not commit an unconditional append \
                     and was not refused as `Busy`: {other:?}. All attempts: \
                     {attempts:?}"
                ),
            };

            let mine = read_ok(
                &observer,
                &query_of(&["Written"], &[("writer", writer.as_str())]),
                ReadOptions::new(),
            )
            .await;
            assert_eq!(
                mine.len(),
                BATCH,
                "contender {index}'s batch must be in the store whole"
            );

            let last = sorted_positions(&mine).pop();
            assert_eq!(
                last,
                Some(returned),
                "`append` must return the position of the caller's own last \
                 event. Contender {index} was told {returned:?} and its own \
                 events are at {:?} — a store that answers with its head hands \
                 the caller a checkpoint that skips somebody else's batch",
                sorted_positions(&mine)
            );
        }

        RuleOutcome::Ran
    }

    /// An append answered `Busy` left nothing in the store.
    ///
    /// ES-43's no-effect half, and the half no other rule can see. A refusal
    /// that wrote nothing and a refusal that wrote the batch return the same
    /// value, so the only way to tell them apart is to read back what the
    /// refused contender would have written. Each contender here appends a
    /// batch carrying a tag of its own, so that read names exactly one caller's
    /// events and nobody else's.
    ///
    /// The defect is `BusyAfterWriteStore` in the proof artefact. It commits
    /// the batch and then answers `Busy`, which is what an adapter does when it
    /// treats a client-side deadline that fired after `COMMIT` was sent as a
    /// transient refusal, or reclassifies a `SQLITE_BUSY` without asking whether
    /// the rows were already written. A caller that believes the answer re-runs
    /// the command, and an unconditional append lands twice.
    ///
    /// # It observes, and does not force
    ///
    /// No portable way exists to make a store answer `Busy`, and ES-43 never
    /// obliges one to. So this rule races [`CONTENDERS`] contenders and checks
    /// every `Busy` answer it happens to get. Against a store that never
    /// reports `Busy` it passes on its anchor alone, and that is what ES-43
    /// asks of such a store. The deterministic arm lives in the testkit's own
    /// `tests/contended_store_instruments.rs`, where `contend_next` makes
    /// refusals certain.
    ///
    /// Each append is *conditional*, on a query only that contender writes to.
    /// Such a condition can never legitimately be violated. It is here because
    /// a store that retries serialisation failures only runs that path for a
    /// conditional append, and that path is where a `Busy` is most likely to
    /// come from.
    ///
    /// The committed contenders are read back too, and that anchor is not
    /// decoration. Without it a store whose reads return nothing would pass the
    /// `Busy` half vacuously, because an empty answer is exactly what that half
    /// asks for.
    pub async fn a_busy_append_left_nothing_behind<F>(open: impl AsyncFn() -> F) -> RuleOutcome
    where
        F: Fixture,
        F::Store: EventStore + Send,
    {
        /// Events per contender. Two, so that a store which wrote part of a
        /// batch before refusing is caught as surely as one that wrote all of it.
        const BATCH: usize = 2;

        let fixture = open().await;
        let writers: Vec<String> = (0..CONTENDERS).map(|index| format!("b{index}")).collect();
        let queries: Vec<Query> = writers
            .iter()
            .map(|writer| query_of(&["Written"], &[("writer", writer.as_str())]))
            .collect();
        let guards: Vec<_> = queries
            .iter()
            .map(|query| condition(query.clone()))
            .collect();
        let batches: Vec<Vec<_>> = writers
            .iter()
            .map(|writer| {
                (0..BATCH)
                    .map(|_| tagged_event("Written", &[("writer", writer.as_str())]))
                    .collect()
            })
            .collect();

        let stores = connect_many(&fixture, CONTENDERS).await;
        let attempts = race(stores, |index, store| {
            crate::block_on(async {
                Attempt::of(store.append(&batches[index], Some(&guards[index])).await)
            })
        });

        assert!(
            attempts.iter().any(|attempt| attempt.position().is_some()),
            "no contender committed, out of {CONTENDERS}, so the anchor below \
             has nothing to read and a store whose reads return nothing would \
             pass. Attempts: {attempts:?}"
        );

        // A `Busy` contender's absence is checked below, so the settle is what
        // keeps a batch it wrote anyway from hiding above a frontier.
        settle!(fixture);
        let observer = fixture.connect().await;
        for (index, query) in queries.iter().enumerate() {
            let mine = read_ok(&observer, query, ReadOptions::new()).await;
            match &attempts[index] {
                Attempt::Busy => assert!(
                    mine.is_empty(),
                    "contender {index} was refused as `Busy`, and {} of its \
                     events are in the store at {:?}. `Busy` promises that the \
                     batch took no effect (ES-43), and a caller that believes it \
                     runs the command again. An outcome the store cannot vouch \
                     for must be reported as `Store`",
                    mine.len(),
                    sorted_positions(&mine)
                ),
                Attempt::Committed(_) => assert_eq!(
                    mine.len(),
                    BATCH,
                    "contender {index} committed, so its batch must be in the \
                     store whole"
                ),
                // A violated condition, or a store error. Neither is this
                // rule's to judge: no other contender writes to this query, so a
                // violation is a spurious conflict, which is
                // `k_disjoint_boundaries_never_conflict`'s defect, and
                // an ambiguous `Store` answer is allowed to have written.
                Attempt::Rejected | Attempt::Failed(_) => {}
            }
        }

        RuleOutcome::Ran
    }

    /// A reader running against a live writer never sees part of a batch.
    ///
    /// ES-18's atomicity from the only side that can observe it. A sequential
    /// rule can assert that a *rejected* batch left nothing behind
    /// ([`append_is_atomic`](crate::rules::append_is_atomic)); it cannot assert
    /// that an *accepted* batch was never visible half-written, because by the
    /// time a sequential reader looks, the append has returned. The shape this
    /// rejects is a row-at-a-time insert loop outside a transaction, which is
    /// what an adapter writes when its driver has no multi-row insert and it
    /// forgets the `BEGIN`.
    ///
    /// # Two halves, and only one of them is deterministic
    ///
    /// The **post-hoc** half is: once every writer has finished, every batch is
    /// present and complete. That holds on every run and rejects a store that
    /// permanently loses part of a batch.
    ///
    /// The **live** half is a sampling test, and saying so is better than
    /// implying otherwise. The reader loops until the writers signal completion
    /// and checks every batch it can see; a store that is *never* caught
    /// mid-batch passes. It cannot flake in the direction that matters — a
    /// conformant store has no partial state to be caught in, so this half never
    /// fails a correct adapter — and the loop is bounded by the writers rather
    /// than by a count or a clock, so there is nothing here for CF-33 to object
    /// to. What it can do is fail to catch a genuine defect on an unlucky run,
    /// which is why the proof artefact's `RowAtATimeStore` does not rely on luck:
    /// it holds each partial batch open until the reader has completed a read
    /// that started after the partial write, counted under a mutex the writers
    /// wait on, so the rejection is a rendezvous rather than a
    /// race.
    ///
    /// That rendezvous needs the reader to *exist* before the first writer runs,
    /// and a spawned thread is not a scheduled one. `observe_while_writing`
    /// below therefore completes one read on the rule's own thread before the
    /// scope opens — spelled plainly rather than as an intra-doc link, because
    /// it is private and linking to it from a public item is a rustdoc warning
    /// the gate denies. The comment there records what its absence was measured
    /// costing.
    pub async fn a_concurrent_reader_never_sees_a_partial_batch<F>(
        open: impl AsyncFn() -> F,
    ) -> RuleOutcome
    where
        F: Fixture,
        F::Store: EventStore + Send,
    {
        /// Concurrent writers. One reader runs alongside them.
        const WRITERS: usize = 4;
        /// Batches each writer appends, one after another.
        const ROUNDS: usize = 4;
        /// Events per batch. Three, so that "some but not all" has two ways to
        /// happen rather than one.
        const BATCH: usize = 3;

        let fixture = open().await;

        // One event *type* per batch, so a reader can group by it with no tag
        // parsing. The type is the batch's identity; `BATCH` copies of it are
        // one unit of work.
        let types: Vec<String> = (0..WRITERS)
            .flat_map(|writer| (0..ROUNDS).map(move |round| format!("Batch{writer}x{round}")))
            .collect();
        let batches: Vec<Vec<_>> = types
            .iter()
            .map(|name| (0..BATCH).map(|_| event(name)).collect())
            .collect();

        let mut stores = connect_many(&fixture, WRITERS + 1).await;
        // The reader's handle is the odd one out, so it comes off the end and
        // the writers keep dense indices.
        let Some(reading) = stores.pop() else {
            panic!("connect_many returned nothing for {WRITERS} writers and a reader");
        };

        // One attempt per batch, in `types` order: writer-major, round-minor,
        // which is the order `observe_while_writing` joins them in.
        let (attempts, sightings) =
            observe_while_writing(stores, reading, &batches, &types, ROUNDS, BATCH);
        let failures: Vec<&Attempt> = attempts
            .iter()
            .filter(|attempt| !attempt.is_unconditional_outcome())
            .collect();
        assert!(
            failures.is_empty(),
            "an unconditional append has nothing to be rejected by, so each one \
             must commit or be refused as `Busy` (ES-43). Got {failures:?}"
        );
        let committed = attempts
            .iter()
            .filter(|attempt| attempt.position().is_some())
            .count();
        assert!(
            committed > 0,
            "no batch committed, out of {}: every append was refused as `Busy`, \
             so there was never a batch in flight to be caught part-written",
            attempts.len()
        );

        // The read-failure half, and it comes first because a run whose reads
        // failed says nothing about atomicity either way. Reported by its own
        // name: an adapter told that its `append` writes rows outside a
        // transaction goes looking for a missing `BEGIN` in code that has one,
        // and the defect is in its read path under contention.
        //
        // Distinct messages rather than every occurrence: the reader polls in a
        // tight loop, so a store that cannot be read at all yields one line per
        // pass and thousands of identical copies bury the count.
        let mut distinct = sightings.unreadable.clone();
        distinct.sort_unstable();
        distinct.dedup();
        assert!(
            sightings.unreadable.is_empty(),
            "the store could not be read while an append was in flight, on {} \
             of the reader's passes. That is a defect in the read path under \
             contention rather than a partial batch, and this run says nothing \
             about atomicity either way. Distinct errors: {distinct:?}",
            sightings.unreadable.len()
        );

        assert!(
            sightings.partial.is_empty(),
            "a reader observed {} batch(es) part-written: {:?}. Either every \
             event of a batch is visible or none is (ES-18), and a reader that \
             can see half of one can build a decision model from a command that \
             never completed",
            sightings.partial.len(),
            sightings.partial
        );

        // The post-hoc half. This one is deterministic, and it is the only half
        // that settles: the live reads above run while writers are in flight,
        // where a frontier store's lag is legitimate and a settle would wait on
        // the writers it is meant to observe.
        settle!(fixture);
        let observer = fixture.connect().await;
        let all = read_ok(&observer, &Query::all(), ReadOptions::new()).await;
        assert_eq!(
            all.len(),
            committed * BATCH,
            "every event of every acknowledged batch must still be there once \
             the writers have finished, and nothing more: {committed} of {} \
             batches committed, and a `Busy` refusal wrote nothing (ES-43)",
            attempts.len()
        );
        for (name, attempt) in types.iter().zip(&attempts) {
            // A busy batch is `a_busy_append_left_nothing_behind`'s question.
            if attempt.is_busy() {
                continue;
            }
            let found = read_ok(
                &observer,
                &query_of_types(&[name.as_str()]),
                ReadOptions::new(),
            )
            .await;
            assert_eq!(
                found.len(),
                BATCH,
                "batch `{name}` was acknowledged and must be present whole"
            );
        }

        RuleOutcome::Ran
    }

    /// Runs `writers` in parallel with one reader, and returns what each saw.
    ///
    /// Extracted from the rule above rather than inlined, and not only because
    /// `clippy::too_many_lines` said so: the shape here is the one thing in this
    /// family that is *not* symmetric — one role reads, the others write — and
    /// it is easier to check that the reader is stopped by the writers rather
    /// than by anything else when the two are the whole of one function.
    fn observe_while_writing<S: EventStore + Send>(
        writers: Vec<S>,
        reading: S,
        batches: &[Vec<Event>],
        types: &[String],
        rounds: usize,
        batch: usize,
    ) -> (Vec<Attempt>, Sightings) {
        let done = AtomicBool::new(false);

        // One read on *this* thread before any writer is spawned, and it is
        // load-bearing rather than a warm-up.
        //
        // `Scope::spawn` starts a thread; it does not schedule one. The writer
        // phase below is a few dozen appends of in-memory work with no I/O in
        // it, so on a host with no spare core — an oversubscribed CI runner is
        // the case measured — every writer can finish before the reader's thread
        // is scheduled even once. The live half then samples a store that is
        // already quiescent and degenerates silently into the post-hoc half,
        // which is the worst failure an instrument has: it keeps passing.
        //
        // This read establishes a happens-before that no scheduler can take
        // away — a read of this store has completed before the first append is
        // issued — so a store that synchronises against its readers has one to
        // find. The proof artefact's `RowAtATimeStore` is exactly that store,
        // and without this line it was measured losing its rejection on ten of
        // twenty-four oversubscribed runs.
        //
        // The result is dropped rather than asserted on. Nothing has been
        // appended yet, so there is no batch it could have seen part of, and a
        // store whose reads fail outright is reported by the reader thread —
        // which calls the same function and folds the failure into
        // `Sightings::unreadable`, where the rule names it as the read failure
        // it is. Asserting here would put a second, differently-worded failure
        // in front of that one.
        drop(incomplete_batches(&reading, types, batch));

        std::thread::scope(|scope| {
            // The reader's handle is *moved* into its thread, so the bound stays
            // `S: Send`. Capturing `&reading` instead would demand `S: Sync` —
            // exactly the bound this family was written to do without — and the
            // compiler says so in terms: *cannot be shared between threads
            // safely*. `done` and `types` are shared, so they are rebound as
            // references before the `move` closure can swallow them whole.
            let flag = &done;
            let names = types;
            let reader = scope.spawn(move || {
                let mut partial = Sightings::default();
                // Bounded by the writers rather than by a count or a clock: the
                // flag is set once every writer has joined, and the final pass
                // below runs after it, so the loop cannot spin forever and
                // cannot exit before the writers have started.
                while !flag.load(Ordering::Acquire) {
                    partial.absorb(incomplete_batches(&reading, names, batch));
                }
                partial.absorb(incomplete_batches(&reading, names, batch));
                partial
            });

            let writing: Vec<_> = writers
                .into_iter()
                .enumerate()
                .map(|(writer, store)| {
                    scope.spawn(move || {
                        crate::block_on(async {
                            let mut attempts = Vec::with_capacity(rounds);
                            for round in 0..rounds {
                                let index = writer * rounds + round;
                                attempts
                                    .push(Attempt::of(store.append(&batches[index], None).await));
                            }
                            attempts
                        })
                    })
                })
                .collect();

            // Every writer is joined and its result *held* before anything is
            // propagated, because the order here is the difference between a
            // named failure and a hung CI job.
            //
            // The obvious spelling — `resume_unwind` inside the join loop — is
            // a deadlock. The reader's only exit is `done`, and `resume_unwind`
            // would leave the loop before `done` is set; `std::thread::scope`
            // then waits for every scoped thread *even while unwinding*, so the
            // reader spins forever on a flag nobody will ever set and the scope
            // never returns. There is deliberately no watchdog anywhere in this
            // family (CF-33), so that converts a store panicking under
            // contention — precisely the class of store this family is pointed
            // at — into a silent timeout naming no rule.
            //
            // Setting the flag first costs one `Vec` and keeps the payload
            // intact, which is what `race`'s note says the `resume_unwind` is
            // for: the proof artefact's panic hook still sees the original
            // message and its original location.
            let joined: Vec<std::thread::Result<Vec<Attempt>>> = writing
                .into_iter()
                .map(std::thread::ScopedJoinHandle::join)
                .collect();
            done.store(true, Ordering::Release);
            let observed = reader.join();

            let mut committed = Vec::new();
            for writer in joined {
                match writer {
                    Ok(attempts) => committed.extend(attempts),
                    Err(payload) => std::panic::resume_unwind(payload),
                }
            }

            match observed {
                Ok(partial) => (committed, partial),
                Err(payload) => std::panic::resume_unwind(payload),
            }
        })
    }

    /// What one pass of the reader saw, with the two defects kept apart.
    ///
    /// Two fields rather than one `Vec<String>`, in the shape
    /// `k_disjoint_boundaries_never_conflict` uses 260 lines above and
    /// for its stated reason: a single message describing two defects is a
    /// message that identifies neither. A batch seen half-written is ES-18. A
    /// read that fails outright is a defect this rule is entitled to name — the
    /// helper's own documentation was always right about that — but it is a
    /// *different* one, and folding it into the atomicity list told an adapter
    /// whose read had gone `SQLITE_BUSY` that its `append` was writing rows
    /// outside a transaction.
    ///
    /// Both fields are `Vec<String>` because this crosses a thread boundary and
    /// must be `Send`: batch names and rendered errors, never a `Result`
    /// carrying `S::Error`, which has no `Send` bound (ES-6 is deferred).
    #[derive(Debug, Default)]
    struct Sightings {
        /// Batches the store was showing incompletely. ES-18's failure.
        partial: Vec<String>,
        /// Reads that failed outright, rendered. Not ES-18's failure.
        unreadable: Vec<String>,
    }

    impl Sightings {
        /// Folds one pass into the running total.
        fn absorb(&mut self, pass: Self) {
            self.partial.extend(pass.partial);
            self.unreadable.extend(pass.unreadable);
        }
    }

    /// One pass: which batches the store is currently showing incompletely, and
    /// whether it could be read at all.
    ///
    /// Runs on the reader's thread, so everything it returns is `Send`.
    fn incomplete_batches<S: EventStore>(store: &S, types: &[String], batch: usize) -> Sightings {
        let seen: Vec<SequencedEvent> = match crate::block_on(happenstance_core::collect(
            store.read(&Query::all(), ReadOptions::new()),
        )) {
            Ok(events) => events,
            Err(err) => {
                return Sightings {
                    partial: Vec::new(),
                    unreadable: std::vec![format!("{err}")],
                };
            }
        };

        Sightings {
            partial: types
                .iter()
                .filter(|name| {
                    let count = seen
                        .iter()
                        .filter(|event| event.event_type().as_str() == name.as_str())
                        .count();
                    count != 0 && count != batch
                })
                .cloned()
                .collect(),
            unreadable: Vec::new(),
        }
    }

    /// A guard is checked against an **unconditional** append racing it.
    ///
    /// Every other rule here races writers of one kind. This one races two: on
    /// each boundary, one append that writes `SeatHeld`, guarded by *no
    /// `SeatTaken` here yet*, and one that carries no condition and writes
    /// `SeatTaken`. ES-25 does not ask how the matching event was written, so
    /// the guarded append may commit only if it is the earlier of the two.
    ///
    /// # Rejects
    ///
    /// A store that checks a guard only against writers that are themselves
    /// guarded: `SERIALIZABLE` for a conditional append and `READ COMMITTED`
    /// for the rest, on the argument that an append with no condition conflicts
    /// with nothing. PostgreSQL tracks serialisation conflicts only between
    /// `SERIALIZABLE` transactions, so the guarded append never learns of the
    /// other. `UnguardedWritersUnseenStore` in the proof artefact is that
    /// adapter.
    ///
    /// # What is asserted, and when it can miss
    ///
    /// The log is read back once every contender has finished, and no guarded
    /// append may sit above an event its own guard forbids. Position order is
    /// what a guard is decided over, so the verdict needs no clock and no
    /// record of who ran first. A conformant store passes on every schedule; a
    /// broken one is caught only on a boundary where the two overlapped, which
    /// is why there are [`CONTENDERS`]` / 2` boundaries rather than one. A
    /// store that refuses every rival as `Busy` puts no guard to the test and
    /// passes: refusing is allowed (ES-43), and a rule cannot make it stop.
    pub async fn a_guard_holds_against_a_concurrent_unconditional_append<F>(
        open: impl AsyncFn() -> F,
    ) -> RuleOutcome
    where
        F: Fixture,
        F::Store: EventStore + Send,
    {
        let duels: Vec<Duel> = (0..CONTENDERS / 2)
            .map(|index| {
                let seat = format!("s{index}");
                Duel {
                    forbidden: query_of(&["SeatTaken"], &[("seat", seat.as_str())]),
                    guarded: tagged_event("SeatHeld", &[("seat", seat.as_str())]),
                    rival: tagged_event("SeatTaken", &[("seat", seat.as_str())]),
                    rival_guard: None,
                }
            })
            .collect();
        no_guard_is_overtaken(open, &duels).await
    }

    /// A guard is checked against another guarded append that it can see and
    /// that cannot see it.
    ///
    /// On each boundary, one append is guarded by *no `SeatTaken` here yet* and
    /// writes `SeatHeld`; the other writes `SeatTaken`, guarded by a query that
    /// neither of them writes to. The first guard reads what the second append
    /// writes, and nothing reads back the other way.
    ///
    /// # Rejects
    ///
    /// A store that refuses a pair of guarded appends only when each
    /// invalidates the other. That is what running *every* append
    /// `SERIALIZABLE` buys on its own: with one dependency there is no cycle,
    /// so PostgreSQL commits both, in either order, and the guarded one can
    /// hold the higher position. [`exactly_one_of_n_contenders_commits`] cannot
    /// see it, because contenders for one boundary all invalidate each other.
    /// `MutualConflictsOnlyStore` in the proof artefact is that adapter.
    ///
    /// What is asserted, and when it can miss, is as
    /// [`a_guard_holds_against_a_concurrent_unconditional_append`] says.
    pub async fn a_guard_holds_against_a_one_way_overlap<F>(
        open: impl AsyncFn() -> F,
    ) -> RuleOutcome
    where
        F: Fixture,
        F::Store: EventStore + Send,
    {
        let duels: Vec<Duel> = (0..CONTENDERS / 2)
            .map(|index| {
                let seat = format!("s{index}");
                let block = format!("b{index}");
                Duel {
                    forbidden: query_of(&["SeatTaken"], &[("seat", seat.as_str())]),
                    guarded: tagged_event("SeatHeld", &[("seat", seat.as_str())]),
                    rival: tagged_event("SeatTaken", &[("seat", seat.as_str())]),
                    rival_guard: Some(condition(query_of(
                        &["BlockClosed"],
                        &[("block", block.as_str())],
                    ))),
                }
            })
            .collect();
        no_guard_is_overtaken(open, &duels).await
    }

    /// Two appends that race: one guarded, and one that writes what the guard
    /// forbids.
    struct Duel {
        /// What the guarded append requires the store not to hold, anywhere.
        forbidden: Query,
        /// The event the guarded append writes, which does not match
        /// `forbidden`.
        guarded: Event,
        /// The event its rival writes, which matches `forbidden`.
        rival: Event,
        /// The rival's own condition, which nothing in the race violates.
        rival_guard: Option<AppendCondition>,
    }

    /// History that matches no guard here and sorts between their event types.
    ///
    /// PostgreSQL records what a `SERIALIZABLE` transaction read by index page.
    /// In a log of a few events every type shares one page, so a rival appears
    /// to read what the guarded append writes, and the one-way overlap turns
    /// into a mutual one that the server does refuse. These types are long
    /// enough to spread the index over several pages, as real history would,
    /// and the batch is no longer than VT-24 obliges every store to take.
    fn unrelated_history() -> Vec<Event> {
        /// VT-24's floor on a store's events-per-batch ceiling.
        const EVENTS: usize = 128;

        (0..EVENTS)
            .map(|index| event(&format!("Filler{index:0200}")))
            .collect()
    }

    /// Runs the duels one after another, then asserts that no guarded append
    /// committed above an event its guard forbids.
    async fn no_guard_is_overtaken<F>(open: impl AsyncFn() -> F, duels: &[Duel]) -> RuleOutcome
    where
        F: Fixture,
        F::Store: EventStore + Send,
    {
        let fixture = open().await;
        let guards: Vec<AppendCondition> = duels
            .iter()
            .map(|duel| condition(duel.forbidden.clone()))
            .collect();

        {
            let setup = fixture.connect().await;
            append_ok(&setup, &unrelated_history()).await;
        }

        // Attempt 2n is duel n's guarded append and 2n + 1 is its rival.
        //
        // One duel at a time, so that each guard has exactly one rival. Raced
        // together, a store that tracks conflicts by index page is refused by
        // the other duels often enough to hide what this one shows: 1 to 5
        // boundaries in 32 broken on live PostgreSQL, against 15 to 32, in
        // `happenstance-postgres` as it was before ADR-0121 (the runs are in
        // the pull request that closes #588).
        let mut attempts = Vec::with_capacity(duels.len() * 2);
        for (duel, guard) in duels.iter().zip(&guards) {
            let stores = connect_many(&fixture, 2).await;
            attempts.extend(race(stores, |index, store| {
                let (event, guard) = if index == 0 {
                    (&duel.guarded, Some(guard))
                } else {
                    (&duel.rival, duel.rival_guard.as_ref())
                };
                crate::block_on(async {
                    Attempt::of(store.append(core::slice::from_ref(event), guard).await)
                })
            }));
        }

        // A rival told `ConditionViolated` is a conflict that does not exist,
        // which is `k_disjoint_boundaries_never_conflict`'s question.
        let failures: Vec<&Attempt> = attempts
            .iter()
            .filter(|attempt| matches!(attempt, Attempt::Failed(_)))
            .collect();
        assert!(
            failures.is_empty(),
            "a contender must commit, be told `ConditionViolated`, or be refused \
             as `Busy` (ES-43). Got {failures:?}"
        );
        assert!(
            attempts.iter().any(|attempt| attempt.position().is_some()),
            "no contender committed, out of {}, so the store made no \
             progress at all. All attempts: {attempts:?}",
            attempts.len()
        );

        settle!(fixture);
        let observer = fixture.connect().await;
        let guarded = attempts.iter().step_by(2);
        let rivals = attempts.iter().skip(1).step_by(2);
        let mut overtaken = Vec::new();
        for (duel, (guarded, rival)) in duels.iter().zip(guarded.zip(rivals)) {
            let forbidden = read_ok(&observer, &duel.forbidden, ReadOptions::new()).await;
            // The anchor. A read that missed the rival's event would make
            // every guard here look kept.
            assert!(
                rival.position().is_none() || !forbidden.is_empty(),
                "a rival was told it committed at {:?}, and a read made after \
                 every contender finished does not hold its event",
                rival.position()
            );
            // Only the rival's event is forbidden, so this is its position.
            overtaken.extend(
                sorted_positions(&forbidden)
                    .first()
                    .copied()
                    .zip(guarded.position())
                    .filter(|(earliest, committed)| earliest < committed),
            );
        }
        assert!(
            overtaken.is_empty(),
            "{} of {} guarded appends committed above an event their own guard \
             forbids, as (forbidden, committed): {overtaken:?}. The store must \
             reject an append if it holds an event matching the guard (ES-25), \
             whoever wrote that event and whatever condition they wrote it \
             under. A guard that is not checked against every concurrent writer \
             lets two commands each believe they were first",
            overtaken.len(),
            duels.len()
        );

        RuleOutcome::Ran
    }
}

// ---------------------------------------------------------------------
// Helpers shared by the rules
//
// Bounded on `EventStore` rather than on `Fixture`, for `suite.rs`'s reason:
// they operate on a handle, and a handle is a store. `Send` is absent here and
// present on the rules, which is exactly the seam: these run on the rule's own
// thread and never cross one.
// ---------------------------------------------------------------------

/// Opens `count` handles onto one backing store.
///
/// Sequentially, on the rule's own thread. A fixture whose `connect` is itself
/// contended is not what any rule here is testing, and opening the handles in
/// parallel would put a second variable into every failure message.
async fn connect_many<F: Fixture>(fixture: &F, count: usize) -> Vec<F::Store> {
    let mut stores = Vec::with_capacity(count);
    for _ in 0..count {
        stores.push(fixture.connect().await);
    }
    stores
}

/// Appends and unwraps, failing the test with context on error.
async fn append_ok<S: EventStore>(store: &S, events: &[Event]) -> SequencePosition {
    match store.append(events, None).await {
        Ok(position) => position,
        Err(err) => panic!("unconditional append should succeed, got {err:?}"),
    }
}

/// Reads and unwraps, failing the test with context on error.
async fn read_ok<S: EventStore>(
    store: &S,
    query: &Query,
    options: ReadOptions,
) -> Vec<SequencedEvent> {
    match collect(store.read(query, options)).await {
        Ok(events) => events,
        Err(err) => panic!("read should succeed, got {err:?}"),
    }
}

/// The positions of a read result, ascending.
///
/// Sorted rather than taken in read order, because every assertion built on it
/// is about the *set* the store assigned. `read` already returns ascending
/// order and a rule that relied on that would be asserting ES-8 by accident,
/// under a name that says nothing about it.
fn sorted_positions(events: &[SequencedEvent]) -> Vec<SequencePosition> {
    let mut positions: Vec<SequencePosition> = events.iter().map(|event| event.position).collect();
    positions.sort_unstable();
    positions
}

// =====================================================================
// The enumeration, the emitter, and the macro
// =====================================================================

/// Hands the complete concurrency rule set to `$callback`.
///
/// This family's single enumeration (CF-22). It lives here beside the rules it
/// names for `model.rs`'s reason: `cargo xtask spec-trace` reads `suite.rs`, and
/// a rule written there would need a clause of its own.
///
/// # Examples
///
/// ```
/// macro_rules! rule_names {
///     ($($name:ident),* $(,)?) => { [ $( stringify!($name) ),* ] };
/// }
///
/// let names = happenstance_testkit::for_each_concurrency_rule!(rule_names);
/// assert!(names.contains(&"exactly_one_of_n_contenders_commits"));
/// ```
#[macro_export]
macro_rules! for_each_concurrency_rule {
    // Raw token trees rather than `$cb:path`, for the reason
    // `for_each_event_store_rule!` records: a parsed `path` fragment cannot sit
    // in callee position inside an expression, which would forbid the
    // `let names = …` form the example above depends on.
    ($($callback:tt)+) => {
        $($callback)+! {
            exactly_one_of_n_contenders_commits,
            k_disjoint_boundaries_never_conflict,
            positions_are_unique_under_concurrent_appends,
            append_returns_the_callers_own_last_position,
            a_busy_append_left_nothing_behind,
            a_concurrent_reader_never_sees_a_partial_batch,
            a_guard_holds_against_a_concurrent_unconditional_append,
            a_guard_holds_against_a_one_way_overlap,
        }
    };
}

/// Emits one `#[tokio::test(flavor = "multi_thread")]` per concurrency rule.
///
/// The multi-thread flavour is not what makes the contenders parallel — that is
/// [`std::thread::scope`], inside the rules — but an adapter whose own futures
/// need a reactor under them will want one, and a `current_thread` runtime whose
/// only thread is blocked inside a scope cannot drive anything else.
///
/// The caller's crate needs `tokio` with `macros`, `rt` and `rt-multi-thread`.
///
/// The default: an invocation of
/// [`event_store_concurrency_conformance!`](crate::event_store_concurrency_conformance) that names
/// no emitter uses it, and naming it is
/// `emit = happenstance_testkit::emit_concurrency_tokio`.
/// The name is promised (CF-41): renaming or removing it is a major release of
/// this crate.
#[macro_export]
macro_rules! emit_concurrency_tokio {
    ($($name:ident),* $(,)?) => {
        $(
            #[tokio::test(flavor = "multi_thread")]
            async fn $name() {
                $crate::__private::concurrency_rules::$name(__conformance_fixture)
                    .await
                    .report(::core::stringify!($name));
            }
        )*
    };
}

/// Emits one plain `#[test]` per concurrency rule, driven by
/// [`block_on`](crate::block_on).
///
/// Shipped because CF-23's content is that the wrapper is a *parameter*, and a
/// family with exactly one emitter reads as a family that forgot. It is also the
/// honest default for an adapter with no runtime at all: the parallelism is in
/// [`std::thread::scope`], so this emitter races exactly as hard as the tokio
/// one.
///
/// Select it by passing `emit = happenstance_testkit::emit_concurrency_blocking` to
/// [`event_store_concurrency_conformance!`](crate::event_store_concurrency_conformance).
/// The name is promised (CF-41): renaming or removing it is a major release of
/// this crate.
#[macro_export]
macro_rules! emit_concurrency_blocking {
    ($($name:ident),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                $crate::__private::block_on($crate::__private::concurrency_rules::$name(__conformance_fixture))
                    .report(::core::stringify!($name));
            }
        )*
    };
}

/// Generates the concurrency conformance suite for an event store adapter.
///
/// **Opt-in.** An adapter invokes this separately from
/// [`event_store_conformance!`](crate::event_store_conformance), and an adapter
/// whose store is `!Send` — the Cloudflare Durable Object is the workspace's —
/// cannot invoke it and must not be expected to. The bound is
/// `F::Store: EventStore + Send`: the *handle* has to be movable between
/// threads, which is precisely the property ADR-0001 exists to keep optional.
///
/// It does not exist on `wasm32-unknown-unknown`, which has no threads to race
/// on. Gate the invocation as this crate's own
/// `tests/memory_concurrency_conformance.rs` does.
///
/// # Examples
///
/// ```
/// # macro_rules! ignore { ($($t:tt)*) => {} }
/// # ignore! {
/// use happenstance_testkit::fixtures::MemoryFixture;
///
/// happenstance_testkit::event_store_concurrency_conformance!(MemoryFixture::new());
/// # }
/// ```
#[macro_export]
macro_rules! event_store_concurrency_conformance {
    (mod_name = $mod_name:ident, emit = $emit:path, fixture = $fixture:expr) => {
        mod $mod_name {
            #![allow(clippy::unwrap_used, unused_imports)]

            use super::*;

            // Named exactly as `event_store_conformance!`'s is, so a
            // caller-supplied emitter — CF-23's extension point — drives any of
            // the three families without knowing which one it was handed.
            //
            // `ConcurrentFixture` rather than `Fixture`, and that trait exists
            // for this line: an opaque return type carries only the bounds
            // written on it, so `impl Fixture` would leave every rule's
            // `F::Store: Send` unprovable at the call site.
            async fn __conformance_fixture() -> impl $crate::__private::ConcurrentFixture {
                $fixture
            }

            $crate::for_each_concurrency_rule!($emit);
        }
    };
    (mod_name = $mod_name:ident, attributes = $attributes:tt, fixture = $fixture:expr) => {
        $crate::__emitter_with_attributes!($mod_name $ concurrency_rules $attributes);
        $crate::event_store_concurrency_conformance!(
            mod_name = $mod_name,
            emit = $mod_name,
            fixture = $fixture
        );
    };
    (mod_name = $mod_name:ident, fixture = $fixture:expr) => {
        $crate::event_store_concurrency_conformance!(
            mod_name = $mod_name,
            emit = $crate::emit_concurrency_tokio,
            fixture = $fixture
        );
    };
    ($fixture:expr) => {
        $crate::event_store_concurrency_conformance!(
            mod_name = dcb_concurrency_conformance,
            emit = $crate::emit_concurrency_tokio,
            fixture = $fixture
        );
    };
}
