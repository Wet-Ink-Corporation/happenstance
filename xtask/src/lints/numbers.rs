//! Published pages state no version or suite count that nothing checks (#595).
//!
//! Two kinds of number go stale on a front page with nobody touching the page.
//! A dependency line names the version to install, and the release after it is
//! another number. A count of rules, tests or clauses is right until somebody
//! adds one. At `0.9.0` four READMEs named the wrong version, and one count
//! read as both 100 and 108.
//!
//! * **A version is checked.** On every page here, a dependency line naming one
//!   of our crates, or a third-party crate the workspace depends on, must agree
//!   with the version the root manifest holds.
//! * **A count is refused.** The page says what the suite holds a store to, not
//!   how many. Rule counts in `COUNT_BEARING_DOCS` stay, because
//!   `stated_rule_counts` checks those against the rule files.
//!
//! # What this does not verify
//!
//! A count under [`SMALLEST_COUNT`] passes: "five rules span a restart" sits
//! beside the five and is read with them. So does a count of anything but
//! rules, tests or clauses. A version is read only where it is written as a
//! dependency line, so "since `0.4.0`" is left alone, as history should be. The
//! upgrade guides are not read, because their versions are the two they are
//! between.
//!
//! It rides `stated_crate_counts`'s line in `stated_rule_counts`, for the
//! reasons `msrv.rs` gives.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::{COUNT_BEARING_DOCS, REPORTING, bare, cardinal, list, prose_of};
use super::{publishable_from_package_rs, workspace_root};

/// The manifest every version on a page is held to.
const WORKSPACE_MANIFEST: &str = "Cargo.toml";

/// The smallest count worth refusing. Below it a count is a short list the
/// reader can see, beside what it counts.
const SMALLEST_COUNT: usize = 10;

/// How many words before the noun a count may stand: `108 of 108 gated tests`.
const REACH: usize = 3;

/// What this lint refuses to see counted.
const COUNTED: [&str; 6] = ["rule", "rules", "test", "tests", "clause", "clauses"];

/// A dependency line: the crate, and the requirement written for it.
///
/// `name = "0.9"` or `name = { version = "0.9", … }`. A line scan rather than a
/// TOML parse, because `xtask` has no TOML parser and the pages write a
/// dependency on one line.
fn requirement(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.split_once('=')?;
    let name = name.trim();
    let is_name = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !is_name {
        return None;
    }
    let value = value.trim_start();
    let quoted = match value.strip_prefix('{') {
        Some(table) => {
            let (_, version) = table.split_once("version")?;
            version.trim_start().strip_prefix('=')?.trim_start()
        }
        None => value,
    };
    let (version, _) = quoted.strip_prefix('"')?.split_once('"')?;
    Some((name, version))
}

/// The version of each crate a page could name, from the root manifest.
///
/// Ours move together, so each publishable crate has `[workspace.package]`'s
/// version whether or not `[workspace.dependencies]` repeats it.
fn held_versions(manifest: &str, ours: Vec<String>) -> Result<BTreeMap<String, String>> {
    let mut section = "";
    let mut held = BTreeMap::new();
    let mut version = None;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
        } else if let Some((name, required)) = requirement(line) {
            match section {
                "[workspace.package]" if name == "version" => version = Some(required.to_owned()),
                "[workspace.dependencies]" => {
                    held.insert(name.to_owned(), required.to_owned());
                }
                _ => {}
            }
        }
    }
    let Some(version) = version else {
        bail!("{WORKSPACE_MANIFEST} declares no `version` in `[workspace.package]`");
    };
    held.extend(ours.into_iter().map(|name| (name, version.clone())));
    Ok(held)
}

/// Whether `stated` names `held` as far as it goes: `0.9` agrees with `0.9.0`.
///
/// A pre-release has to be named in full. Cargo never resolves `1.0` to
/// `1.0.0-rc.1`, so the shorter line would install nothing. Build metadata
/// (`+...`) is not handled, because nothing here is versioned with it.
fn agrees(stated: &str, held: &str) -> bool {
    let operators = ['=', '^', '~', ' '];
    let stated = stated.trim_start_matches(operators);
    let held = held.trim_start_matches(operators);
    if held.contains('-') {
        return stated == held;
    }
    let mut held = held.split('.');
    stated.split('.').all(|part| held.next() == Some(part))
}

/// Every dependency line on `page` that disagrees with `held`.
fn stale_versions(doc: &str, page: &str, held: &BTreeMap<String, String>) -> Vec<String> {
    page.lines()
        .enumerate()
        .filter_map(|(n, line)| {
            let (name, stated) = requirement(line.trim())?;
            let held = held.get(name)?;
            (!agrees(stated, held)).then(|| {
                format!(
                    "{doc}:{} — asks for `{name}` {stated}, and {WORKSPACE_MANIFEST} holds {held}",
                    n + 1
                )
            })
        })
        .collect()
}

/// Every count of rules, tests or clauses on `page` that nothing checks.
fn unchecked_counts(doc: &str, page: &str) -> Vec<String> {
    let rules_are_checked = COUNT_BEARING_DOCS.contains(&doc);
    let mut problems = Vec::new();
    let mut fenced = false;
    // The last few words, so a count and its noun may sit on two lines. A blank
    // line or a fence ends the sentence they would have to share.
    let mut before: Vec<&str> = Vec::new();
    for (n, line) in page.lines().enumerate() {
        let line = line.trim().trim_start_matches('>').trim();
        if line.starts_with("```") {
            fenced = !fenced;
        }
        if fenced || line.is_empty() {
            before.clear();
            continue;
        }
        for word in line.split_whitespace() {
            let noun = bare(word).to_ascii_lowercase();
            let checked_elsewhere = rules_are_checked && noun.starts_with("rule");
            if COUNTED.contains(&noun.as_str()) && !checked_elsewhere {
                let count = before
                    .iter()
                    .rev()
                    .take(REACH)
                    .find_map(|word| cardinal(bare(word)))
                    .filter(|count| *count >= SMALLEST_COUNT);
                if let Some(count) = count {
                    problems.push(format!("{doc}:{} — counts {count} {noun}", n + 1));
                }
            }
            before.push(word);
        }
    }
    problems
}

/// The published pages: each publishable crate's root and README, and the
/// repository's own.
fn front_pages(ours: &[String]) -> Vec<String> {
    ours.iter()
        .flat_map(|name| {
            [
                format!("crates/{name}/README.md"),
                format!("crates/{name}/src/lib.rs"),
            ]
        })
        .chain(["README.md".to_owned()])
        .collect()
}

/// The guide's pages, but for the upgrade guides.
fn guide_pages(root: &Path) -> Result<Vec<String>> {
    let mut pages = Vec::new();
    for entry in fs::read_dir(root.join("docs")).context("reading docs/")? {
        let name = entry.context("reading docs/")?.file_name();
        let name = name.to_string_lossy();
        if name.ends_with(".md") && !name.starts_with("upgrading-") {
            pages.push(format!("docs/{name}"));
        }
    }
    pages.sort_unstable();
    Ok(pages)
}

/// Every published page's versions agree with the manifest, and none counts
/// rules, tests or clauses.
///
/// # Errors
///
/// Returns an error if the manifest or a page cannot be read, if no page names a
/// version at all, listing every stale version and unchecked count, or if `out`
/// cannot be written.
pub(super) fn published_numbers_are_checked(out: &mut impl io::Write) -> Result<()> {
    let root = workspace_root()?;
    let read =
        |doc: &str| fs::read_to_string(root.join(doc)).with_context(|| format!("reading {doc}"));
    let ours = publishable_from_package_rs(&root)?;
    let front = front_pages(&ours);
    let guide = guide_pages(&root)?;
    let held = held_versions(&read(WORKSPACE_MANIFEST)?, ours)?;

    let mut stated = 0usize;
    let mut problems = Vec::new();
    for (docs, counts_too) in [(&front, true), (&guide, false)] {
        for doc in docs {
            let page = prose_of(doc, &read(doc)?);
            stated += page
                .lines()
                .filter_map(|line| requirement(line.trim()))
                .filter(|(name, _)| held.contains_key(*name))
                .count();
            problems.extend(stale_versions(doc, &page, &held));
            if counts_too {
                problems.extend(unchecked_counts(doc, &page));
            }
        }
    }

    if stated == 0 {
        bail!("no published page names a version, so this check read the wrong lines");
    }
    if problems.is_empty() {
        return writeln!(
            out,
            "  {stated} stated version(s) agree with {WORKSPACE_MANIFEST}, and no front page \
             states a count nothing checks"
        )
        .context(REPORTING);
    }
    list(out, &problems)?;
    bail!(
        "{} stale number(s) on published pages (#595). Correct a version. Remove a count: say \
         what the suite holds a store to, and let `-- --list` say how many.",
        problems.len()
    )
}

#[cfg(test)]
mod tests {
    use super::{agrees, held_versions, requirement, stale_versions, unchecked_counts};

    const MANIFEST: &str = "[workspace.package]\nversion = \"0.9.0\"\n\
        [workspace.dependencies]\n# a comment = \"1\"\n\
        rusqlite = { version = \"0.41\", default-features = false }\nbytes = \"1.10\"\n";

    #[test]
    fn a_dependency_line_is_read_in_both_spellings_and_nothing_else_is() {
        assert_eq!(
            requirement("happenstance = \"0.9\"   # the store"),
            Some(("happenstance", "0.9"))
        );
        assert_eq!(
            requirement("sqlx = { features = [\"postgres\"], version = \"0.8\" }"),
            Some(("sqlx", "0.8"))
        );
        assert_eq!(requirement("let name = \"0.9\";"), None);
        assert_eq!(requirement("local = { path = \"../local\" }"), None);
        assert_eq!(requirement("It has shipped since `0.9.0`."), None);
    }

    #[test]
    fn a_requirement_agrees_as_far_as_it_goes() {
        assert!(agrees("0.9", "0.9.0"));
        assert!(agrees("=0.9.0", "0.9.0"));
        assert!(!agrees("0.8", "0.9.0"));
        assert!(!agrees("0.9.1", "0.9.0"));
        assert!(!agrees("0.9", "0.90.0"));
    }

    #[test]
    fn a_pre_release_has_to_be_named_in_full() {
        assert!(agrees("1.0.0-rc.1", "1.0.0-rc.1"));
        assert!(agrees("=1.0.0-rc.1", "1.0.0-rc.1"));
        for stated in ["1", "1.0", "1.0.0", "1.0.0-rc", "1.0.0-rc.2"] {
            assert!(!agrees(stated, "1.0.0-rc.1"), "{stated}");
        }
        // The release after the candidate: a line left behind is stale.
        assert!(!agrees("1.0.0-rc.1", "1.0.0"));
    }

    #[test]
    fn a_stale_version_is_reported_for_ours_and_for_a_driver() {
        let held = held_versions(MANIFEST, vec!["happenstance-sqlite".to_owned()])
            .expect("the manifest has a version");
        let page = "```toml\nhappenstance-sqlite = \"0.8\"\nrusqlite = \"0.40\"\n\
                    bytes = \"1\"\nserde_json = \"9\"\n```\n";
        let problems = stale_versions("README.md", page, &held);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].starts_with("README.md:2"), "{problems:?}");
        assert!(problems[1].starts_with("README.md:3"), "{problems:?}");
    }

    #[test]
    fn a_manifest_without_a_version_is_an_error() {
        assert!(held_versions("[workspace.dependencies]\n", Vec::new()).is_err());
    }

    #[test]
    fn a_count_is_refused_across_a_line_break_and_in_a_quote() {
        for page in [
            "> **108 of 108** gated\n> tests passed",
            "One hundred rules, each",
            "The 83 named rules that",
            "holds all forty-one clauses",
        ] {
            assert_eq!(unchecked_counts("README.md", page).len(), 1, "{page}");
        }
    }

    #[test]
    fn what_is_not_a_large_count_is_left_alone() {
        for page in [
            "Five rules write before the restart",
            "a payload of 65,536 bytes, which a rule checks",
            "the 95\n\nrules of the suite",
            "```console\nrunning 107 tests\n```",
            "PostgreSQL 17.10 runs the tests",
        ] {
            assert!(unchecked_counts("README.md", page).is_empty(), "{page}");
        }
    }

    #[test]
    fn a_rule_count_stays_where_another_step_checks_it() {
        let page = "All nineteen rules, and nineteen tests";
        let problems = unchecked_counts(super::super::TESTKIT_README, page);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].ends_with("tests"), "{problems:?}");
    }
}
