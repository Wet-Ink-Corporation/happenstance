//! A rule that a store refuses says which of its own lines was refused (#718).
//!
//! The rules append and read through shared helpers. Left alone, a helper's
//! panic names the helper's line whichever rule called it, which tells an
//! adapter author nothing. So the message also carries the line that made the
//! call, and this file holds it to that.
//!
//! Native only, because it reads the panic back with `catch_unwind`.

#![cfg(not(target_arch = "wasm32"))]

use std::panic::{AssertUnwindSafe, catch_unwind};

use happenstance_testkit::fixtures::{MemoryFixture, MemoryHandle};
use happenstance_testkit::{Capability, Fixture, RuleOutcome, SendFaultyStore, block_on, rules};

const SUITE: &str = include_str!("../src/suite.rs");

/// The reference fixture behind a store that was told what to refuse.
struct RefusingFixture(SendFaultyStore<MemoryHandle>);

impl Fixture for RefusingFixture {
    type Store = SendFaultyStore<MemoryHandle>;

    const SECOND_HANDLE: Capability = Capability::SUPPORTED;
    const REOPEN: Capability = Capability::declined("these tests never reopen");
    const MID_BATCH_FAULT: Capability = Capability::declined("these tests never ask for one");
    const READ_FAULT: Capability = Capability::declined("these tests arm the store themselves");

    async fn connect(&self) -> Self::Store {
        self.0.clone()
    }
}

fn store() -> SendFaultyStore<MemoryHandle> {
    SendFaultyStore::new(block_on(MemoryFixture::new().connect()))
}

/// The message a rule failed with.
fn failure(rule: impl Future<Output = RuleOutcome>) -> String {
    let payload = catch_unwind(AssertUnwindSafe(|| block_on(rule)))
        .expect_err("the store was told to refuse, so the rule must fail");
    *payload
        .downcast::<String>()
        .expect("a formatted panic carries a String")
}

/// The source line that `message` says made the refused call, after checking
/// that it is inside `rule`.
fn blamed_line<'a>(message: &str, rule: &str) -> &'a str {
    let (_, rest) = message
        .split_once("(called at ")
        .unwrap_or_else(|| panic!("no call site in: {message}"));
    let mut place = rest.trim_end_matches(')').rsplitn(3, ':').skip(1);
    let line: usize = place.next().expect("a line").parse().expect("a number");
    let file = place.next().expect("a file");
    assert!(file.ends_with("suite.rs"), "blamed {file}: {message}");

    let owner = SUITE
        .lines()
        .take(line)
        .filter_map(|text| text.trim_start().strip_prefix("pub async fn "))
        .last()
        .expect("a rule starts above the blamed line");
    assert!(
        owner.starts_with(&format!("{rule}<")),
        "blamed a line of `{owner}`, not of `{rule}`: {message}"
    );
    SUITE.lines().nth(line - 1).expect("the line exists")
}

#[test]
fn a_refused_append_names_the_rules_own_line() {
    let message = failure(rules::head_is_the_highest_visible_position(async || {
        RefusingFixture(store().violate_next(1))
    }));

    assert!(message.contains("append should succeed"), "{message}");
    let line = blamed_line(&message, "head_is_the_highest_visible_position");
    assert!(line.contains("append_ok(&store"), "blamed `{line}`");
}

#[test]
fn a_failed_read_names_the_rules_own_line() {
    let message = failure(rules::read_defaults_to_ascending_order(async || {
        RefusingFixture(store().fail_next_read(1))
    }));

    assert!(message.contains("read should succeed"), "{message}");
    let line = blamed_line(&message, "read_defaults_to_ascending_order");
    assert!(line.contains("read_ok(&store"), "blamed `{line}`");
}
