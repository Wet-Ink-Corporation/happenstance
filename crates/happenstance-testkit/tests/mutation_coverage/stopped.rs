//! What `a_stopped_writer_never_lands_beneath_an_observed_position` rejects
//! (#589): the store whose reads forget a writer that has a position and no
//! row, and the two ways a fixture can claim `Fixture::STOPPED_WRITER` and stop
//! nobody.

use core::marker::PhantomData;

use happenstance_core::{EventId, EventType, SequencedEvent};
use happenstance_testkit::{Armed, Capability, Fixture, rules};

use crate::correct::{self, LogStore, dense};
use crate::variants::{FrontierLog, Membership};

/// A store that shows every committed row, whoever is still writing beneath it.
///
/// It is what a database sequence gives an adapter that adds nothing, and what
/// #570 was in `happenstance-postgres` and `happenstance-neon`: a frontier that
/// did not know about a writer holding a position.
///
/// [`PreCommitPositionFixture`](super::PreCommitPositionFixture) is the same
/// defect in a store that suspends where a poll can find it. This one suspends
/// only a writer the fixture stopped, as an adapter that hands its work to a
/// server does, so it passes every rule but the one that stops a writer.
///
/// It is [`FrontierStore`](crate::variants::FrontierStore) over
/// [`Held`](crate::variants::Held) with one difference, which rows a read
/// shows.
#[derive(Debug)]
pub(crate) struct Unfenced;

impl Membership for Unfenced {
    const NAME: &'static str = "UnfencedWriterStore";

    fn contains(log: &FrontierLog, id: EventId) -> bool {
        correct::contains(log.held(), id)
    }

    // THE DEFECT: the frontier takes no notice of an unfinished writer.
    fn visible(log: &FrontierLog) -> &[SequencedEvent] {
        log.visible_whoever_is_writing()
    }
}

/// What a fixture that stops nobody answers when it is armed.
trait EmptyArming: 'static {
    /// The answer its `arm_stopped_writer` gives.
    const ANSWER: Armed;
}

/// The override that was never written. The answer is the provided body's.
#[derive(Debug)]
struct Forgotten;

impl EmptyArming for Forgotten {
    const ANSWER: Armed = Armed::Nothing;
}

/// The override that says it armed the store and did not.
#[derive(Debug)]
struct Empty;

impl EmptyArming for Empty {
    const ANSWER: Armed = Armed::Staged;
}

/// A fixture over a correct store that claims `STOPPED_WRITER` with nothing
/// behind it.
///
/// Not in `for_each_mutant!`, because each store there runs the whole suite and
/// this one is ordinary to every rule but one. The tests below run that one.
#[derive(Debug)]
struct UnstoppedFixture<A> {
    store: LogStore,
    arming: PhantomData<A>,
}

impl<A> UnstoppedFixture<A> {
    fn open() -> Self {
        Self {
            store: LogStore::new(dense),
            arming: PhantomData,
        }
    }
}

impl<A: EmptyArming> Fixture for UnstoppedFixture<A> {
    type Store = LogStore;

    const SECOND_HANDLE: Capability = Capability::SUPPORTED;
    const REOPEN: Capability = Capability::declined("no rule here reopens this instrument");
    // THE DEFECT: the claim.
    const STOPPED_WRITER: Capability = Capability::SUPPORTED;

    async fn connect(&self) -> Self::Store {
        self.store.clone()
    }

    async fn arm_stopped_writer(&self, _event_type: &EventType) -> Armed {
        A::ANSWER
    }
}

/// Rejects dropping the check on the arming's answer.
#[test]
#[should_panic(expected = "the arming: a fixture declaring `STOPPED_WRITER` supported")]
fn a_forgotten_override_fails_at_the_arming() {
    let _ran = happenstance_testkit::block_on(
        rules::a_stopped_writer_never_lands_beneath_an_observed_position(async || {
            UnstoppedFixture::<Forgotten>::open()
        }),
    );
}

/// Rejects dropping the check that a writer was really stopped: the rule would
/// then judge two appends that never overlapped, and pass any store.
#[test]
#[should_panic(expected = "finished before any writer stopped")]
fn an_override_that_stops_nobody_fails_at_the_staging() {
    let _ran = happenstance_testkit::block_on(
        rules::a_stopped_writer_never_lands_beneath_an_observed_position(async || {
            UnstoppedFixture::<Empty>::open()
        }),
    );
}
