//! The clauses each event-store and projection rule checks, as the test kit
//! prints them when a rule fails (#719).
//!
//! The published crate cannot read the specification, so it carries a copy of
//! this much of it. The copy is generated here and held here: `--write` makes
//! it true and every other run fails while it is not.
//!
//! The sync test kit has no copy. A sync rule returns a `Violation`, which
//! names its clause already.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::{fs, io};

use anyhow::{Context, Result};

use super::{Clause, Mode, RULE_FILES, collect_rules, read};

/// The file `crates/happenstance-testkit/src/clauses.rs` compiles in.
const TABLE: &str = "crates/happenstance-testkit/src/clauses.txt";

/// The families whose rules panic, and so whose harness prints the clause.
const TESTKIT: &str = "crates/happenstance-testkit/";

/// Compares the committed table with the clauses, or rewrites it.
///
/// # Errors
///
/// When a rule file or the table cannot be read, or the table or `out` cannot
/// be written.
pub(super) fn sync(
    out: &mut impl io::Write,
    root: &Path,
    clauses: &[Clause],
    mode: Mode,
    problems: &mut Vec<String>,
) -> Result<()> {
    let mut suites = String::new();
    for file in RULE_FILES.iter().filter(|file| file.starts_with(TESTKIT)) {
        suites.push_str(&read(root, file)?);
    }
    let table = table_of(clauses, &suites);
    // No table yet is a table that says nothing, which `--write` can repair.
    let committed = read(root, TABLE).unwrap_or_default();
    // A checkout on Windows may hold the same text with other line endings.
    if committed.lines().eq(table.lines()) {
        return Ok(());
    }
    if mode == Mode::Write {
        fs::write(root.join(TABLE), &table).with_context(|| format!("rewriting {TABLE}"))?;
        writeln!(out, "rewrote {TABLE}").context("saying what was rewritten")?;
    } else {
        problems.push(format!(
            "{TABLE} does not say what the clauses' `Rule:` lines say. Run \
             `cargo xtask spec-trace --write`; a failing rule prints this table."
        ));
    }
    Ok(())
}

/// One line for each rule in `suites`, in name order: `rule: CLAUSE, CLAUSE`.
///
/// A rule no clause names is left out. Check 6 already fails on one.
fn table_of(clauses: &[Clause], suites: &str) -> String {
    let rules = collect_rules(suites);
    let mut checks: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for clause in clauses {
        for rule in clause.rules.iter().filter(|rule| rules.contains(*rule)) {
            let claimed = checks.entry(rule).or_default();
            if !claimed.contains(&clause.id.as_str()) {
                claimed.push(&clause.id);
            }
        }
    }
    let mut table = String::new();
    for (rule, clauses) in checks {
        // Writing to a `String` cannot fail.
        let _ = writeln!(table, "{rule}: {}", clauses.join(", "));
    }
    table
}

#[cfg(test)]
mod tests {
    use super::table_of;
    use crate::spec_trace::parse_clauses;

    const SPEC: &str = "\
#### ES-1 — first `[FROZEN]`

- **Rule:** `a_shared_rule`, `a_rule_of_one`.

#### ES-2 — second `[FROZEN]`

- **Rule:** `a_shared_rule`, `a_rule_of_another_kit`.
";
    const SUITES: &str = "\
    pub async fn a_rule_of_one<F: Fixture>(
    pub async fn a_shared_rule<F: Fixture>(
";

    #[test]
    fn a_rule_lists_every_clause_that_names_it_and_no_other_rule_is_listed() {
        assert_eq!(
            table_of(&parse_clauses(SPEC), SUITES),
            "a_rule_of_one: ES-1\na_shared_rule: ES-1, ES-2\n"
        );
    }

    /// The defect this exists for: a clause that moves must change the table.
    #[test]
    fn moving_a_clause_changes_the_table() {
        let moved = SPEC.replace("`a_shared_rule`, `a_rule_of_one`", "`a_rule_of_one`");
        assert_eq!(
            table_of(&parse_clauses(&moved), SUITES),
            "a_rule_of_one: ES-1\na_shared_rule: ES-2\n"
        );
    }
}
