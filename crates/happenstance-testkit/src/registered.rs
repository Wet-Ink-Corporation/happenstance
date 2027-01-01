//! Whether the rules of a mounted suite are tests, asked of the test binary
//! itself (#780).
//!
//! The `attributes = [...]` form puts the caller's attributes on each rule,
//! the test attribute included. Without that one the rules are ordinary
//! functions: nothing runs them, and the suite passes. The compiler does not
//! say so either, because rustc keeps its dead-code warnings quiet for code
//! that another crate's macro wrote.
//!
//! No macro can tell a test attribute from any other, since a runtime may call
//! its own whatever it likes. The finished binary can: its harness lists every
//! test it holds. So the `attributes` form adds one test that runs the binary
//! again with `--list` and looks for each rule.

use std::io::Write;
use std::process::Command;

/// What `--list` prints for this test binary, one `path: test` a line.
///
/// # Errors
///
/// If the binary cannot be run again. A cross-compiled test under an emulator
/// may not be able to start itself.
fn listing() -> std::io::Result<String> {
    let output = Command::new(std::env::current_exe()?)
        .arg("--list")
        .output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "`--list` ended with {}",
            output.status
        )));
    }
    let listing = String::from_utf8_lossy(&output.stdout).into_owned();
    // The caller is a test, so a listing that names none is not a listing.
    if !listing.lines().any(|line| line.ends_with(": test")) {
        return Err(std::io::Error::other("`--list` named no test at all"));
    }
    Ok(listing)
}

/// The `rules` of `module` that `listing` does not name as tests.
///
/// `module` is what `module_path!()` gives, which starts with the crate's name.
/// The listing leaves that out. A test inside a module named after the rule
/// counts too, because that is where a parametrising attribute puts its cases.
fn missing<'a>(listing: &str, module: &str, rules: &[&'a str]) -> Vec<&'a str> {
    let inside = module
        .split_once("::")
        .map_or_else(String::new, |(_, inside)| format!("{inside}::"));
    let tests: Vec<&str> = listing
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .filter_map(|test| test.strip_prefix(inside.as_str()))
        .collect();
    rules
        .iter()
        .filter(|rule| {
            !tests.iter().any(|test| {
                test.strip_prefix(**rule)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
            })
        })
        .copied()
        .collect()
}

/// Fails unless every one of `rules` is a test in `module` of this binary.
///
/// Prints a `SKIP` line and returns when the binary cannot list its tests.
///
/// # Panics
///
/// If a rule is not a test, naming each one that is not.
pub fn assert_rules_are_tests(module: &str, rules: &[&str]) {
    let listing = match listing() {
        Ok(listing) => listing,
        Err(error) => {
            // Ignored on purpose (H-10), as `RuleOutcome::report_to` does: a
            // closed pipe says nothing about the store.
            let _ignored = writeln!(
                std::io::stderr().lock(),
                "SKIP every_rule_is_a_test in {module}: this binary could not \
                 list its tests: {error}"
            );
            return;
        }
    };
    let missing = missing(&listing, module, rules);
    assert!(
        missing.is_empty(),
        "{} of the {} rules in {module} are not tests, so nothing runs them: {}.\n\n\
         `attributes = [...]` replaces the test attribute, so the list has to \
         include one, as in `attributes = [#[tokio::test] #[ignore = \"needs a \
         server\"]]`.",
        missing.len(),
        rules.len(),
        missing.join(", ")
    );
}

#[cfg(test)]
mod tests {
    use super::{assert_rules_are_tests, missing};

    const LISTING: &str =
        "suite::one: test\nother::two: test\nsuite::three: benchmark\n\n2 tests\n";

    #[test]
    fn a_rule_is_found_only_in_its_own_module() {
        assert_eq!(
            missing(LISTING, "krate::suite", &["one", "two"]),
            vec!["two"]
        );
    }

    #[test]
    fn a_rule_is_not_found_by_part_of_another_name() {
        assert_eq!(
            missing(LISTING, "krate::suite", &["ne", "on"]),
            vec!["ne", "on"]
        );
    }

    #[test]
    fn a_rule_is_found_by_the_cases_an_attribute_made_of_it() {
        let cases = "suite::one::case_1: test\nsuite::one::case_2: test\n";
        assert!(missing(cases, "krate::suite", &["one"]).is_empty());
    }

    #[test]
    fn a_function_that_is_not_listed_as_a_test_is_missing() {
        assert_eq!(missing(LISTING, "krate::suite", &["three"]), vec!["three"]);
    }

    #[test]
    fn a_test_in_this_binary_is_found() {
        assert_rules_are_tests(module_path!(), &["a_test_in_this_binary_is_found"]);
    }

    #[test]
    #[should_panic(expected = "1 of the 2 rules")]
    fn a_rule_that_is_no_test_fails_by_name() {
        assert_rules_are_tests(
            module_path!(),
            &["a_test_in_this_binary_is_found", "forgot_the_attribute"],
        );
    }
}
