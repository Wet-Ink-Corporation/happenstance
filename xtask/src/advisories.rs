//! The advisory check, run only when the dependencies move (#611).
//!
//! An advisory is published on somebody else's clock. While the gate ran it on
//! every change, one published overnight turned every open pull request red,
//! each for a crate its diff never touched (#387 and #496 both did). So the
//! gate now splits what `cargo deny` checks. Licences, bans and sources run
//! every time, because only a manifest can break them. Advisories run here, and
//! only when the change touches a manifest, a lock file or `deny.toml`. The
//! `advisories` job in `ci.yml` runs them weekly whatever has changed, and
//! opens an issue for what it finds.
//!
//! A release is covered by the same rule: its pull request raises the version in
//! every manifest, so it is never one this step waves through.
//!
//! # When the base cannot be found
//!
//! The check runs. "Git could not say what changed" and "nothing changed" are
//! opposite facts, and only the second is a reason to skip.
//!
//! # What this does not verify
//!
//! That a skipped advisory is known to anyone. That is the weekly job's claim,
//! and this module prints a line naming it so a green gate does not read as
//! "no advisory applies".

use std::collections::BTreeSet;
use std::io;
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::spec_trace::workspace_root;
use crate::{affected, lint_kb};

/// This step, as `OPTIONAL` holds it. The whole row, for the reason
/// `lint_workflows::STEP` gives.
pub(crate) const STEP: crate::Step = crate::Step {
    name: "advisories, when the dependencies change",
    program: "cargo",
    args: &[
        "run",
        "--locked",
        "--quiet",
        "-p",
        "xtask",
        "--",
        "advisories",
    ],
    env: &[],
    probe: Some(&["cargo", "deny", "--version"]),
};

/// Run `cargo deny check advisories` if this change touches a dependency.
///
/// # Errors
///
/// When the check finds an advisory or cannot be launched, or when `out`
/// cannot be written.
pub(crate) fn run(out: &mut impl io::Write) -> Result<()> {
    let root = workspace_root()?;
    let changed =
        lint_kb::resolve_base(&root).and_then(|base| affected::changed_files(&root, &base));

    let (check, reason) = decide(&changed);
    writeln!(out, "  {reason}").context(REPORTING)?;
    if !check {
        return Ok(());
    }

    let status = Command::new("cargo")
        .current_dir(&root)
        .args(["deny", "--locked", "check", "advisories"])
        .status()
        .context("failed to launch `cargo deny`")?;
    if !status.success() {
        bail!("`cargo deny check advisories` failed with {status}");
    }
    Ok(())
}

/// The context a refused write of this step's report carries.
const REPORTING: &str = "writing the advisory step's report";

/// Whether to check, and the line that says why.
fn decide(changed: &Result<BTreeSet<String>>) -> (bool, String) {
    match changed {
        Err(err) => (
            true,
            format!("checking: could not tell what changed ({err:#})"),
        ),
        Ok(paths) => paths.iter().find(|path| moves_a_dependency(path)).map_or(
            (
                false,
                "not checked: this change touches no manifest, lock file or deny.toml. The weekly \
                 `advisories` job in ci.yml checks them regardless"
                    .to_owned(),
            ),
            |path| (true, format!("checking: {path} changed")),
        ),
    }
}

/// Whether a changed path can alter which crates, at which versions, are checked
/// against which advisories.
///
/// By file name, so a crate added tomorrow counts without being listed. It also
/// counts the manifests outside the workspace, which `cargo deny` does not read:
/// an extra check costs seconds, and a list of exceptions would have to be kept.
fn moves_a_dependency(path: &str) -> bool {
    path == "deny.toml" || matches!(path.rsplit('/').next(), Some("Cargo.toml" | "Cargo.lock"))
}

#[cfg(test)]
mod tests {
    use anyhow::anyhow;

    use super::*;

    fn checks(paths: &[&str]) -> bool {
        let changed = paths.iter().map(|path| (*path).to_owned()).collect();
        decide(&Ok(changed)).0
    }

    #[test]
    fn a_change_to_code_or_prose_does_not_check_advisories() {
        assert!(!checks(&[]));
        assert!(!checks(&[
            "crates/happenstance-core/src/memory.rs",
            "docs/README.md",
            ".github/workflows/ci.yml",
            "harness/workerd/package-lock.json",
        ]));
    }

    #[test]
    fn a_change_to_any_dependency_file_checks_advisories() {
        for path in [
            "Cargo.toml",
            "Cargo.lock",
            "deny.toml",
            "crates/happenstance-sqlite/Cargo.toml",
        ] {
            assert!(
                checks(&["docs/README.md", path]),
                "{path} was waved through"
            );
        }
    }

    #[test]
    fn a_name_that_only_ends_like_a_manifest_does_not_count() {
        assert!(!checks(&["docs/NotCargo.toml", "docs/deny.toml"]));
    }

    /// The wrong implementation: `changed.unwrap_or_default()`, which reads a
    /// shallow clone as a change that touched nothing and skips the check.
    #[test]
    fn a_base_that_cannot_be_found_checks_rather_than_skipping() {
        let (check, reason) = decide(&Err(anyhow!("this clone is shallow")));
        assert!(check);
        assert!(reason.contains("this clone is shallow"), "{reason}");
    }
}
