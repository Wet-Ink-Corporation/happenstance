//! SY-41's rule against the peers that meet a write group over their own
//! declared limits and get it wrong (#565).
//!
//! The case is a bulk import: 500 rows appended in one call to a hub whose
//! peer declares 128 events a batch. `a_pull_never_stalls_behind_an_oversized_group`
//! lands such a group between two small ones and follows the peer's tokens.
//! [`PagingPeer`] owns a small log and pages it by its declared limits; it
//! carries one [`Defect`], and is otherwise correct. Each defect fails the rule
//! with SY-41 and a message naming it. [`Defect::Absent`] and the peer that
//! refuses the group as `Stop` pass, so the rule is not strict by failing every
//! peer.

#![cfg(not(target_arch = "wasm32"))]

use std::cell::RefCell;
use std::rc::Rc;

use happenstance_sync::{
    Ack, Classify, EventGroup, FailureClass, PeerLimits, PullBatchLimit, Pulled, PushBatch,
    SyncPeer,
};
use happenstance_sync_testkit::{
    Landed, NO_OVERSIZED_GROUP_REASON, RefusalsOf, SyncFixture, Violation, rules,
};
use happenstance_testkit::{Capability, RuleOutcome, block_on};

/// What a [`PagingPeer`] does with a group no page can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Defect {
    /// Sends it whole, in a batch of its own: the control.
    Absent,
    /// Not a defect: refuses the pull as `Stop`, the clause's other arm.
    RefusesAsStop,
    /// Ends the page in front of it, wherever in the page it is, so at the
    /// head the page is empty and the token does not move: #565.
    Stalls,
    /// Steps over it, in silence: the token passes a group nobody was sent.
    StepsOver,
    /// Sends it in two halves.
    Splits,
    /// Sends it whole and keeps filling the page behind it.
    LetsAnotherRide,
    /// Refuses the pull as `Transient`, which a runner retries for ever.
    RefusesAsTransient,
}

/// A refusal, stating the class the peer chose for it.
#[derive(Debug)]
struct Refused(FailureClass);

impl core::fmt::Display for Refused {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "the peer refused the pull as {:?}", self.0)
    }
}

impl core::error::Error for Refused {}

impl Classify for Refused {
    fn class(&self) -> FailureClass {
        self.0
    }
}

/// A peer over a log every handle shares. `Rc` because one test thread drives
/// it, and a `!Send` peer is a valid one (SY-17).
#[derive(Debug)]
struct PagingPeer {
    log: Rc<RefCell<Vec<EventGroup>>>,
    defect: Defect,
}

impl PagingPeer {
    /// The page from `from`, by this peer's treatment of a group that does
    /// not fit, and where the next one starts.
    fn page(&self, from: usize) -> Result<(Vec<EventGroup>, usize), Refused> {
        let log = self.log.borrow();
        let limits = self.limits();
        let mut budget = PullBatchLimit::from(&limits);
        let mut page = Vec::new();
        let mut at = from;
        while let Some(group) = log.get(at) {
            if budget.admits(group) {
                budget.charge(group);
                page.push(group.clone());
                at += 1;
                continue;
            }
            // Over the declared limits by itself, or only too big for what
            // is left of this page?
            if PullBatchLimit::from(&limits).admits(group) {
                break;
            }
            match self.defect {
                Defect::Stalls => break,
                Defect::StepsOver => at += 1,
                Defect::LetsAnotherRide => {
                    page.push(group.clone());
                    page.extend(log.get(at + 1).cloned());
                    at += 2;
                    break;
                }
                _ if !page.is_empty() => break,
                Defect::Absent => return Ok((vec![group.clone()], at + 1)),
                Defect::Splits => {
                    let (head, tail) = group.events.split_at(group.events.len() / 2);
                    let half = |events: &[_]| EventGroup::new(None, events.to_vec());
                    return Ok((vec![half(head), half(tail)], at + 1));
                }
                Defect::RefusesAsStop => return Err(Refused(FailureClass::Stop)),
                Defect::RefusesAsTransient => return Err(Refused(FailureClass::Transient)),
            }
        }
        Ok((page, at))
    }
}

impl SyncPeer for PagingPeer {
    type Error = Refused;
    type Resume = usize;

    async fn pull(&self, from: Option<&usize>) -> Result<Pulled<usize>, Refused> {
        let (page, next) = self.page(from.copied().unwrap_or_default())?;
        Ok(Pulled::new(PushBatch::new(page), next))
    }

    /// Appends every group: the rule pushes each of its events once.
    async fn push(&self, batch: &PushBatch) -> Result<Ack, Refused> {
        let mut ack = Ack::default();
        for event in batch.events() {
            ack.appended += 1;
            ack.confirmed.advance(event.id.store(), event.id.position());
        }
        self.log.borrow_mut().extend(batch.groups.iter().cloned());
        Ok(ack)
    }

    fn limits(&self) -> PeerLimits {
        PeerLimits::minimum()
    }
}

/// What the store behind the peer takes in one write, in events.
#[derive(Debug)]
struct PagingFixture {
    log: Rc<RefCell<Vec<EventGroup>>>,
    defect: Defect,
    ceiling: usize,
}

impl PagingFixture {
    fn new(defect: Defect) -> Self {
        Self::over_a_store_of(defect, usize::MAX)
    }

    fn over_a_store_of(defect: Defect, ceiling: usize) -> Self {
        Self {
            log: Rc::default(),
            defect,
            ceiling,
        }
    }
}

impl SyncFixture for PagingFixture {
    type Peer = PagingPeer;

    async fn connect(&self) -> PagingPeer {
        PagingPeer {
            log: Rc::clone(&self.log),
            defect: self.defect,
        }
    }

    async fn refusals(&self, _peer: &PagingPeer) -> RefusalsOf<PagingPeer> {
        Ok(Vec::new())
    }

    const OVERSIZED_GROUP: Capability = Capability::SUPPORTED;

    async fn land_oversized(
        &self,
        _peer: &PagingPeer,
        group: &EventGroup,
    ) -> Result<Landed, Violation> {
        if group.events.len() > self.ceiling {
            return Ok(Landed::RefusedByStore);
        }
        self.log.borrow_mut().push(group.clone());
        Ok(Landed::Stored)
    }
}

/// The same peer behind a fixture that says nothing about oversized groups.
#[derive(Debug)]
struct Silent(PagingFixture);

impl SyncFixture for Silent {
    type Peer = PagingPeer;

    async fn connect(&self) -> PagingPeer {
        self.0.connect().await
    }

    async fn refusals(&self, peer: &PagingPeer) -> RefusalsOf<PagingPeer> {
        self.0.refusals(peer).await
    }
}

fn verdict(defect: Defect) -> Result<RuleOutcome, Violation> {
    block_on(rules::a_pull_never_stalls_behind_an_oversized_group(
        async || PagingFixture::new(defect),
    ))
}

/// The defect fails the rule under SY-41, with a message containing `names`.
fn fails(defect: Defect, names: &str) {
    let violation = verdict(defect).expect_err("the rule must fail this peer");
    assert_eq!(violation.clause(), "SY-41", "{violation}");
    assert!(
        violation.to_string().contains(names),
        "{defect:?}: expected the message to name {names:?}: {violation}"
    );
}

#[test]
fn the_rule_passes_a_peer_that_sends_the_group_alone() {
    assert_eq!(verdict(Defect::Absent), Ok(RuleOutcome::Ran));
}

#[test]
fn the_rule_passes_a_peer_that_refuses_the_group_as_stop() {
    assert_eq!(verdict(Defect::RefusesAsStop), Ok(RuleOutcome::Ran));
}

/// The peer every adapter in this workspace was until #565.
#[test]
fn the_rule_fails_a_peer_that_answers_with_nothing_for_ever() {
    fails(Defect::Stalls, "an empty batch");
}

#[test]
fn the_rule_fails_a_peer_that_steps_over_the_group() {
    fails(Defect::StepsOver, "an empty batch");
}

#[test]
fn the_rule_fails_a_peer_that_splits_the_group() {
    fails(Defect::Splits, "whole and once");
}

#[test]
fn the_rule_fails_a_peer_that_sends_another_group_beside_it() {
    fails(Defect::LetsAnotherRide, "travels alone");
}

#[test]
fn the_rule_fails_a_peer_that_calls_the_group_transient() {
    fails(Defect::RefusesAsTransient, "as Transient");
}

/// The byte half on its own: a store of 128 events a write takes no group over
/// the declared count, as Neon's does not, and the stall is still caught by
/// the group over the declared bytes.
///
/// Rejects a rule that skips the whole of SY-41 when one shape does not land.
#[test]
fn the_rule_fails_a_peer_whose_store_takes_only_the_byte_shape() {
    let violation = block_on(rules::a_pull_never_stalls_behind_an_oversized_group(
        async || PagingFixture::over_a_store_of(Defect::Stalls, 128),
    ))
    .expect_err("the byte shape alone finds the stall");

    assert_eq!(violation.clause(), "SY-41");
    assert!(violation.to_string().contains("Bytes"), "{violation}");
}

/// Rejects a rule that reports `Ran` against a store no oversized group could
/// be put in, having checked nothing.
#[test]
fn the_rule_skips_a_store_that_takes_neither_shape() {
    let skipped = block_on(rules::a_pull_never_stalls_behind_an_oversized_group(
        async || PagingFixture::over_a_store_of(Defect::Stalls, 1),
    ));

    assert_eq!(
        skipped,
        Ok(RuleOutcome::Skipped {
            capability: "OVERSIZED_GROUP",
            reason: NO_OVERSIZED_GROUP_REASON,
        })
    );
}

/// Rejects a rule that lands a group without checking the capability, or that
/// passes a fixture it could not run against.
#[test]
fn the_rule_skips_a_fixture_that_declines_with_its_reason() {
    let skipped = block_on(rules::a_pull_never_stalls_behind_an_oversized_group(
        async || Silent(PagingFixture::new(Defect::Stalls)),
    ));

    assert_eq!(
        skipped,
        Ok(RuleOutcome::Skipped {
            capability: "OVERSIZED_GROUP",
            reason: happenstance_sync_testkit::UNSTATED_OVERSIZED_GROUP,
        })
    );
}
