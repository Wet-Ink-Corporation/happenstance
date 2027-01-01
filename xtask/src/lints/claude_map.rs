//! `CLAUDE.md`'s repository map names what the tree holds (#617).
//!
//! That file loads on every task, so a wrong map misleads every task. The map
//! once left out an example for weeks, because nothing compared the two.
//!
//! # What this checks
//!
//! Every path the map lists exists, and every crate under [`MAPPED_PARENTS`] is
//! listed. A directory counts as a crate when it holds a `Cargo.toml`.
//!
//! # What this does not verify
//!
//! That a line's description is true, or that a new top-level directory joins
//! the map. The second would need git to tell a tracked directory from a stray
//! one, and this lint also runs in copies of the tree that carry no history.
//!
//! It is wired through `stated_rule_counts`, for the reasons `msrv.rs` gives.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::REPORTING;
use crate::spec_trace::workspace_root;

/// The file that carries the map.
const CLAUDE_MD: &str = "CLAUDE.md";

/// The heading the map's fenced block sits under.
const HEADING: &str = "## Repository map";

/// The directories whose every crate the map must list.
const MAPPED_PARENTS: [&str; 3] = ["crates", "examples", "harness"];

/// The paths the map lists, without their trailing slashes.
///
/// An entry starts in the first column of the fenced block, and a line that is
/// indented continues the entry above it. An entry may open with several
/// directories, so every leading word that ends in `/` is a path. A file is
/// listed by its name alone, which is why the first word always counts.
fn mapped(text: &str) -> BTreeSet<&str> {
    text.lines()
        .skip_while(|line| line.trim_end() != HEADING)
        .skip_while(|line| !line.starts_with("```"))
        .skip(1)
        .take_while(|line| !line.starts_with("```"))
        .filter(|line| !line.starts_with(char::is_whitespace))
        .flat_map(|line| {
            line.split_whitespace()
                .enumerate()
                .take_while(|(index, word)| *index == 0 || word.ends_with('/'))
                .map(|(_, word)| word.trim_end_matches('/'))
        })
        .collect()
}

/// Every way `map` and the tree disagree: a crate in `crates` the map leaves
/// out, and a mapped path for which `exists` answers `false`.
fn problems(
    map: &BTreeSet<&str>,
    crates: &BTreeSet<String>,
    exists: impl Fn(&str) -> bool,
) -> Vec<String> {
    let missing = crates
        .iter()
        .filter(|path| !map.contains(path.as_str()))
        .map(|path| format!("`{path}/` is a crate and the map does not list it"));
    let gone = map
        .iter()
        .filter(|path| !exists(path))
        .map(|path| format!("the map lists `{path}`, which is not in the tree"));
    missing.chain(gone).collect()
}

/// The directories directly under `parent` that hold a `Cargo.toml`.
fn crates_under(root: &Path, parent: &str) -> Result<Vec<String>> {
    let mut found = Vec::new();
    let entries = fs::read_dir(root.join(parent)).with_context(|| format!("listing {parent}"))?;
    for entry in entries {
        let entry = entry.with_context(|| format!("listing {parent}"))?;
        if entry.path().join("Cargo.toml").is_file() {
            found.push(format!("{parent}/{}", entry.file_name().display()));
        }
    }
    Ok(found)
}

/// `CLAUDE.md`'s map lists every crate and nothing that has gone.
///
/// # Errors
///
/// Returns an error if the file or a directory cannot be read, if the map is
/// missing or empty, listing every disagreement [`problems`] finds, or if `out`
/// cannot be written.
pub(super) fn claude_md_maps_the_tree(out: &mut impl io::Write) -> Result<()> {
    let root = workspace_root()?;
    let text =
        fs::read_to_string(root.join(CLAUDE_MD)).with_context(|| format!("reading {CLAUDE_MD}"))?;
    let map = mapped(&text);
    if map.is_empty() {
        bail!("{CLAUDE_MD} has no fenced block under `{HEADING}`, so its map cannot be checked");
    }

    let mut crates = BTreeSet::new();
    for parent in MAPPED_PARENTS {
        crates.extend(crates_under(&root, parent)?);
    }
    let problems = problems(&map, &crates, |path| root.join(path).exists());
    if !problems.is_empty() {
        bail!(
            "claude_md_maps_the_tree: {} problem(s) in {CLAUDE_MD}'s repository map:\n  {}",
            problems.len(),
            problems.join("\n  ")
        );
    }
    writeln!(
        out,
        "claude_md_maps_the_tree: {CLAUDE_MD}'s map lists {} path(s), every one in the tree, and \
         all {} crate(s)",
        map.len(),
        crates.len()
    )
    .context(REPORTING)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "\
# Notes

```
elsewhere/   not the map
```

## Repository map

Prose first.

```
crates/a/       the contract
                spec/ is mentioned here, not listed
.one/  .two/    two frozen records
NOTES.md        a file
```

## After

```
later/   not the map either
```
";

    fn crates(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_map_is_the_first_block_under_its_heading() {
        let expected = BTreeSet::from(["crates/a", ".one", ".two", "NOTES.md"]);
        assert_eq!(mapped(DOC), expected);
    }

    #[test]
    fn a_map_that_matches_has_no_problems() {
        assert!(problems(&mapped(DOC), &crates(&["crates/a"]), |_| true).is_empty());
    }

    #[test]
    fn a_crate_the_map_leaves_out_is_named() {
        let found = problems(&mapped(DOC), &crates(&["crates/a", "crates/b"]), |_| true);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found.iter().all(|p| p.contains("`crates/b/`")), "{found:?}");
    }

    #[test]
    fn a_mapped_path_that_has_gone_is_named() {
        let found = problems(&mapped(DOC), &crates(&["crates/a"]), |path| {
            path != "NOTES.md"
        });
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found.iter().all(|p| p.contains("`NOTES.md`")), "{found:?}");
    }

    #[test]
    fn a_document_without_the_map_yields_nothing() {
        assert!(mapped("# Notes\n\n```\ncrates/a/\n```\n").is_empty());
    }
}
