//! Which clauses of the specification each rule checks, and the line a failing
//! rule prints to say so (#719).
//!
//! A failure tells an adapter author what went wrong. The clause tells them
//! what was promised, which is where a disagreement with a rule has to start.
//!
//! The table is `clauses.txt`, and `cargo xtask spec-trace --write` writes it
//! from the `Rule:` lines of the specification. Without `--write` the same
//! command fails when the two disagree, so a clause that moves takes the line
//! with it.
//!
//! # Why the emitters print it, and no message holds it
//!
//! A rule can fail at any of its assertions, inside a helper it shares with
//! other rules, or inside the store. Only the emitter is around all three. It
//! writes to the stderr handle itself, as a `SKIP` line does and for the reason
//! `RuleOutcome::report` gives.

use std::io::Write;

/// One rule a line: `name: CLAUSE, CLAUSE`.
const TABLE: &str = include_str!("clauses.txt");

/// What `rule` checks, as one line, or `None` for a rule this crate does not
/// ship.
#[must_use]
pub fn clause_line(rule: &str) -> Option<String> {
    let clauses = TABLE
        .lines()
        .filter_map(|line| line.split_once(": "))
        .find_map(|(name, clauses)| (name == rule).then_some(clauses))?;
    Some(format!("{rule} checks {clauses} in spec/SPECIFICATION.md"))
}

/// Held by an emitted test while its rule runs. Prints the rule's clauses if
/// the rule panics, and nothing if it returns.
#[derive(Debug)]
pub struct NamesClauses(&'static str);

impl NamesClauses {
    /// Watches the rule called `rule` until this value is dropped.
    #[must_use = "the clauses are printed when this is dropped, so it has to outlive the rule"]
    pub fn of(rule: &'static str) -> Self {
        Self(rule)
    }

    /// Writes the line to `out` if the rule `failed`.
    fn write_to<W: Write>(&self, out: &mut W, failed: bool) {
        if let Some(line) = failed.then(|| clause_line(self.0)).flatten() {
            // Ignored on purpose (H-10), as `RuleOutcome::report_to` does: the
            // rule has already failed, and a closed pipe cannot make it pass.
            let _ignored = writeln!(out, "FAIL {line}");
        }
    }
}

impl Drop for NamesClauses {
    fn drop(&mut self) {
        self.write_to(&mut std::io::stderr().lock(), std::thread::panicking());
    }
}

#[cfg(test)]
mod tests {
    use super::{NamesClauses, clause_line};
    use crate::__rule_names;

    #[test]
    fn every_shipped_rule_has_a_clause() {
        let missing: Vec<&str> = crate::for_each_event_store_rule!(__rule_names)
            .into_iter()
            .chain(crate::for_each_projection_store_rule!(__rule_names))
            .filter(|rule| clause_line(rule).is_none())
            .collect();
        assert!(missing.is_empty(), "no clause for {missing:?}");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn every_concurrency_rule_has_a_clause() {
        for rule in crate::for_each_concurrency_rule!(__rule_names) {
            assert!(clause_line(rule).is_some(), "no clause for {rule}");
        }
    }

    #[cfg(all(feature = "proptest", not(target_arch = "wasm32")))]
    #[test]
    fn every_model_rule_has_a_clause() {
        for rule in crate::for_each_model_rule!(__rule_names) {
            assert!(clause_line(rule).is_some(), "no clause for {rule}");
        }
    }

    #[test]
    fn a_rule_that_failed_names_its_clauses() {
        let mut out = Vec::new();
        NamesClauses::of("append_is_atomic").write_to(&mut out, true);
        let line = String::from_utf8(out).expect("the line is text");
        assert!(line.starts_with("FAIL append_is_atomic checks ES-"));
        assert!(line.ends_with('\n'));
    }

    #[test]
    fn a_rule_that_passed_prints_nothing() {
        let mut out = Vec::new();
        NamesClauses::of("append_is_atomic").write_to(&mut out, false);
        assert!(out.is_empty());
    }

    #[test]
    fn a_rule_from_somewhere_else_prints_nothing() {
        assert_eq!(clause_line("a_rule_of_the_adapters_own"), None);
    }
}
