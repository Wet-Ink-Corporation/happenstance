//! The changelog's newest section opens with what it means to a user (#610).
//!
//! `CHANGELOG.md`'s entries are written for whoever maintains these crates: they
//! name rules, clauses and records. Somebody upgrading wants to know in a few
//! lines whether the release matters to them, and `scripts/release-notes.sh`
//! publishes a version's section as the GitHub release. So the section opens
//! with [`HEADING`] and a short summary, and the release opens with it too.
//!
//! It is checked while the section is being written and not when the notes are,
//! because the notes are made after the crates are published, which is too late
//! to refuse anything.
//!
//! # What this does not verify
//!
//! That the summary is true or plain, or that the sections below the newest have
//! one: they are dated records and are not rewritten. An empty section passes,
//! which is what a new `[Unreleased]` is.
//!
//! It rides `changelog_scope_matches_publishable`'s line, for the reasons
//! `msrv.rs` gives.

use std::fs;
use std::io;

use anyhow::{Context, Result, bail};

use super::{CHANGELOG, REPORTING, workspace_root};

/// The heading the newest section opens with.
const HEADING: &str = "### What this means for you";

/// The most lines a summary may take. A longer one is the changelog again.
const LONGEST: usize = 8;

/// What is wrong with the newest section's summary, or `None`.
fn problem(changelog: &str) -> Option<String> {
    let mut written = changelog
        .lines()
        .skip_while(|line| !line.starts_with("## ["))
        .skip(1)
        .take_while(|line| !line.starts_with("## ["))
        .skip_while(|line| line.trim().is_empty());

    let opening = written.next()?;
    if opening.trim_end() != HEADING {
        return Some(format!(
            "the newest section opens with {opening:?} and not with `{HEADING}`"
        ));
    }
    // The first paragraph under the heading. What follows it, such as the
    // breaking-change notice, is the maintainers' again.
    let lines = written
        .skip_while(|line| line.trim().is_empty())
        .take_while(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .count();
    match lines {
        0 => Some(format!("`{HEADING}` has nothing under it")),
        1..=LONGEST => None,
        _ => Some(format!(
            "`{HEADING}` runs to {lines} lines, and {LONGEST} is the most a summary may take"
        )),
    }
}

/// The newest section of `CHANGELOG.md` opens with a short summary for users.
///
/// # Errors
///
/// Returns an error if the changelog cannot be read, if its newest section has
/// entries and no summary first, if that summary is empty or too long, or if
/// `out` cannot be written.
pub(super) fn newest_section_opens_with_a_summary(out: &mut impl io::Write) -> Result<()> {
    let changelog = fs::read_to_string(workspace_root()?.join(CHANGELOG))
        .with_context(|| format!("reading {CHANGELOG}"))?;
    if let Some(problem) = problem(&changelog) {
        bail!(
            "{CHANGELOG}: {problem}. Say in three to five plain lines who this release \
             matters to and what they have to do; `scripts/release-notes.sh` publishes it \
             at the top of the GitHub release (#610)."
        );
    }
    writeln!(out, "{CHANGELOG}'s newest section opens with a summary").context(REPORTING)
}

#[cfg(test)]
mod tests {
    use super::{HEADING, LONGEST, problem};

    fn changelog(section: &str) -> String {
        format!(
            "# Changelog\n\nPreamble.\n\n## [Unreleased]\n\n{section}\n\n## [0.1.0]\n\n### Added\n"
        )
    }

    #[test]
    fn a_section_that_opens_with_a_short_summary_passes() {
        let section = format!("{HEADING}\n\nNothing breaks.\n\n### Added\n\n- An entry.");
        assert_eq!(problem(&changelog(&section)), None);
    }

    #[test]
    fn entries_with_no_summary_first_are_refused() {
        let missing = problem(&changelog("### Added\n\n- An entry."));
        assert!(missing.is_some_and(|said| said.contains("### Added")));

        let second = format!("### Added\n\n- An entry.\n\n{HEADING}\n\nToo late.");
        assert!(problem(&changelog(&second)).is_some());
    }

    #[test]
    fn an_empty_or_a_long_summary_is_refused() {
        assert!(problem(&changelog(&format!("{HEADING}\n\n### Added"))).is_some());

        let long = format!("{HEADING}\n\n{}", "A line.\n".repeat(LONGEST + 1));
        assert!(problem(&changelog(&long)).is_some_and(|said| said.contains("9 lines")));
    }

    #[test]
    fn a_new_and_empty_section_passes() {
        assert_eq!(problem(&changelog("")), None);
    }
}
