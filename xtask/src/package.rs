//! Checks that each publishable crate's `.crate` artifact carries its licences
//! and its README (D11).
//!
//! # Why the assertion is the deliverable
//!
//! Cargo packages only what lives inside the package directory. It will not
//! follow a path outside it, and it does not warn when `license = "MIT OR
//! Apache-2.0"` in the manifest is backed by no licence text in the artifact —
//! the metadata is what crates.io renders, so the omission is invisible until
//! someone unpacks the tarball. D11 was exactly that: three crates whose
//! metadata promised two licences neither of which shipped.
//!
//! The fix — copying both files into each crate directory — is a fact about the
//! working tree, and facts about the working tree decay. What makes it stay true
//! is this step. Running `cargo package --list` and discarding its output would
//! be the decorative-gate failure this repository names in CLAUDE.md: a check
//! that cannot fail. So the output is parsed and the three files are asserted,
//! by name, per crate.
//!
//! The wrong implementation this rejects is not hypothetical, and it is already
//! in the workspace: `cargo package -p happenstance-sqlite --list` exits 0,
//! lists seven files, and none of them is one of the three.
//!
//! # Why the set is derived and the hand list kept anyway
//!
//! That stub is not checked, because it is not published. The question is what
//! keeps *that* true. Cargo decides publishability from the manifests, and
//! promoting a stub is the one-line deletion of its `publish = false` — after
//! which the crate ships with neither licence nor README while a hand-written
//! list of names here stays green and silent. A list nothing reconciles is the
//! same decorative gate one level up.
//!
//! So [`publishable_members`] derives the set from `cargo metadata` and
//! [`reconcile`] fails when the list disagrees with it. Deriving alone would
//! keep the step honest, and it is the smaller code; the list is kept because
//! the two artefacts answer different questions. The derivation is the fact —
//! what Cargo will publish. The list is the intention — what we meant to
//! publish. A derived-only step reports "a crate is missing its licences" for
//! two unrelated bugs: a crate deliberately promoted whose files were never
//! copied, and a `publish = false` deleted by accident in a crate nobody meant
//! to ship. Holding both lets the failure say which one moved, and the second
//! bug is the one no other step in the gate would ever notice.
//!
//! # Why the JSON is scanned rather than deserialised
//!
//! `cargo metadata` speaks JSON and this workspace has no JSON parser. Three
//! options, and the trade-off is worth stating because it is the kind of call
//! Rust asks for constantly.
//!
//! Adding `serde_json` to `xtask` would reduce [`scan_publishable`] to about
//! five lines. It also puts a dependency tree into the tool that *is* the gate,
//! to read one field of one command's output — and `xtask` is the crate whose
//! whole value is that it needs nothing to run.
//!
//! Reading `crates/*/Cargo.toml` directly needs no dependency at all and is the
//! most obvious code of the three. It is also wrong for this particular check:
//! the workspace members are globs (`crates/*`, `examples/*`, `xtask`), so a
//! member added under a new path would be invisible to precisely the step that
//! exists to notice new publishable members. The derivation has to come from
//! Cargo, not from a re-implementation of Cargo's glob expansion.
//!
//! What is left is a narrow scan of `cargo metadata --format-version 1
//! --no-deps`, which is what [`scan_publishable`] is. `--format-version 1` pins
//! the schema, `--no-deps` restricts `packages` to workspace members, and the
//! scan reads exactly two keys at exactly one nesting depth. It costs one extra
//! process launch on a step that already launches three, and `--no-deps` skips
//! dependency resolution, so it is the cheapest thing here by a wide margin.
//!
//! # Why the testkit's dev-dependency is read here too
//!
//! ADR-0057's second half. A dev-dependency that carries a version requirement
//! has to resolve from the registry when its crate is packaged, so an adapter
//! that dev-depends on `happenstance-testkit` *with* a version cannot be
//! published until that testkit version is live — for a dependency no consumer
//! of the adapter ever sees. Cargo strips a versionless dev-dependency from the
//! packaged manifest entirely, which is what frees the release order.
//!
//! The root `[workspace.dependencies]` entry lost its `version` key in the same
//! change that wrote [`testkit_dev_dependencies_are_versionless`], and the two
//! halves need each other: an inheriting line is only versionless while the
//! root entry is, and the root entry is only enough while nobody writes an
//! explicit version on a per-crate line. The step reads both, so it is the
//! *next* adapter — the one nobody remembers to check — that it catches.
//!
//! # Why `--allow-dirty`
//!
//! The gate must run on an uncommitted tree — that is the only tree anyone runs
//! it against before pushing. Without the flag `cargo package` refuses outright
//! on any modification, so the step would be skippable in exactly the situation
//! it exists to cover.

use std::collections::BTreeSet;
use std::{io::Write, process::Command};

use anyhow::{Context, Result, bail};

/// The crates this workspace *intends* to publish.
///
/// An intention, not a derivation: [`publishable_members`] reads the fact out of
/// the manifests and [`reconcile`] fails when the two disagree. Both exist so
/// that the failure can say which of them moved — see the module docs.
const PUBLISHABLE: &[&str] = &[
    "happenstance-core",
    "happenstance",
    "happenstance-testkit",
    // Phase 8, and the first *adapter* in the list — it precedes the Cloudflare
    // row because the phases do, not because either is more finished.
    //
    // It arrived by a re-plan rather than by a story noticing it could. The
    // deployment brief had settled the set at three and named four as the
    // alternative that lost, on three grounds; two of them have since been
    // discharged by `sqlite-durable-store` landing its packaging surface, and
    // the third was never an argument against the crate. See
    // `.bklg/from-contract-to-published-library/publication-and-positioning/_decomposition.md`'s
    // *The crate-set decision*, which is the record and answers each ground in
    // turn.
    "happenstance-sqlite",
    // Phase 9. It arrived here in the same
    // change that deleted its `publish = false` — which is the only order that
    // is ever green. Either half alone is the drift [`reconcile`] exists to
    // report: a crate Cargo will publish that this step does not check, or a
    // name here Cargo will not publish.
    "happenstance-cloudflare",
    // Phase 10b, and both arrived together at the release review rather than
    // through a phase. The set was **five, decided**, and that release's handover
    // (`references/history/`) had it under do-not-re-open; the owner re-opened it on the evidence, which
    // is the one party entitled to. What changed is that both crates stopped
    // being skeletons: `happenstance-postgres` clears 132 gated tests against a
    // live server including the concurrency family at 64 contenders, and
    // `happenstance-neon` clears 124 against a live endpoint.
    //
    // Both land here in the same change that deletes their `publish = false`,
    // for the reason the Cloudflare row above records: either half alone is the
    // drift [`reconcile`] exists to report.
    //
    // `happenstance-neon` ships with ES-11's falsifier fired against it and the
    // clause still `[PROVISIONAL]`. That is deliberate rather than overlooked —
    // a provisional clause is one a published crate may fail to satisfy, which
    // is what provisional means, and the crate root says so.
    //
    // `happenstance-ladybug` is NOT here and is retired (ADR-0078): excluded
    // from the workspace at phase 17, so `cargo metadata --no-deps` no longer
    // lists it and [`reconcile`] cannot see it. Before that it was finished and
    // unpublishable — `lbug` does not render on docs.rs, which is this project's
    // bar for a published crate — a second meaning of `publish = false` beside
    // unfinished (`happenstance-sync`). There was a third — finished, and held
    // out of this release — and these two rows are what emptied it.
    //
    // Do not put a double-quoted phrase in a comment inside this array.
    // [`scan_publishable`] reads it by pulling quoted strings out of the block,
    // so a quotation here is indistinguishable from a crate name — which this
    // comment discovered by being written with two of them.
    "happenstance-postgres",
    "happenstance-neon",
    // #108 part E, and the owner's decision to publish both: the replication
    // port, and the suite an outside peer or ingest adapter is measured by.
    // Both are unfinished (no runner, no network peer), which their crate roots
    // say; they are published because each adapter's optional sync feature
    // names the port, and a published crate cannot name an unpublished one.
    //
    // They emptied the last kind of publish = false inside the workspace, the
    // unfinished kind the ladybug note above names. The release workflow is
    // held to this list by [`release_workflow_names_the_publishable_set`],
    // because a tag that publishes an adapter before the port fails halfway.
    "happenstance-sync",
    "happenstance-sync-testkit",
];

/// The files every published artifact must contain.
///
/// Both licences, because `MIT OR Apache-2.0` is a choice the consumer makes and
/// a choice needs both texts to be made. The README, because it is what
/// crates.io renders as the crate's front page and `readme = "README.md"`
/// pointing at a file outside the artifact fails silently.
const REQUIRED_FILES: &[&str] = &["LICENSE-MIT", "LICENSE-APACHE", "README.md"];

/// Runs the packaging check over every publishable crate.
///
/// # Errors
///
/// Returns an error if [`PUBLISHABLE`] no longer matches what the manifests say
/// is publishable, if a publishable crate's testkit dev-dependency carries a
/// version requirement ([`testkit_dev_dependencies_are_versionless`]), if
/// `cargo metadata` or `cargo package --list` cannot be run or fails, or if any
/// crate's artifact is missing one of [`REQUIRED_FILES`], or if `out` cannot be written.
pub(crate) fn run(out: &mut impl Write) -> Result<()> {
    reconcile(out, &publishable_members()?)?;
    testkit_dev_dependencies_are_versionless(out)?;

    let mut missing: Vec<String> = Vec::new();

    // Iterating the hand list rather than the derived set only to get authored
    // order — `reconcile` has just proved the two hold the same names.
    for name in PUBLISHABLE {
        let output = Command::new("cargo")
            .args(["package", "-p", name, "--list", "--allow-dirty", "--locked"])
            .output()
            .with_context(|| format!("failed to launch `cargo package -p {name} --list`"))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!(
                "`cargo package -p {name} --list` failed:\n{}",
                stderr.trim()
            );
        }

        let listing = String::from_utf8_lossy(&output.stdout).into_owned();
        let files: BTreeSet<&str> = listing
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();

        let absent: Vec<&str> = REQUIRED_FILES
            .iter()
            .copied()
            .filter(|f| !files.contains(f))
            .collect();

        if absent.is_empty() {
            writeln!(
                out,
                "{name}: {} files packaged, including {}",
                files.len(),
                REQUIRED_FILES.join(", ")
            )
            .context(REPORTING)?;
        } else {
            for f in absent {
                writeln!(out, "{name}: `{f}` is NOT in the packaged artifact")
                    .context(REPORTING)?;
                missing.push(format!("{name} is missing {f}"));
            }
        }
    }

    if !missing.is_empty() {
        bail!(
            "{} file(s) promised by manifest metadata but absent from the artifact: {}. Copy the \
             file into the crate directory — Cargo will not follow a path outside it.",
            missing.len(),
            missing.join(", ")
        );
    }

    release_workflow_names_the_publishable_set(out)
}

/// Fails when [`PUBLISHABLE`] and the manifests disagree, naming the direction.
///
/// The two directions are two different bugs with two different remedies, which
/// is the whole reason both sets exist; a message that merely said "they differ"
/// would throw away the only information the pair carries.
///
/// # Errors
///
/// Returns an error if either set contains a name the other does not, or if
/// `out` cannot be written.
fn reconcile(out: &mut impl Write, derived: &BTreeSet<String>) -> Result<()> {
    let declared: BTreeSet<&str> = PUBLISHABLE.iter().copied().collect();

    let promoted: Vec<&str> = derived
        .iter()
        .map(String::as_str)
        .filter(|name| !declared.contains(name))
        .collect();
    let withdrawn: Vec<&str> = declared
        .iter()
        .copied()
        .filter(|name| !derived.contains(*name))
        .collect();

    let mut faults: Vec<String> = Vec::new();

    if !promoted.is_empty() {
        faults.push(format!(
            "Cargo will publish {} but this step does not check it. If the crate was promoted on \
             purpose, copy {} into its directory and add its name to PUBLISHABLE in \
             xtask/src/package.rs; if not, its `publish = false` has gone missing.",
            promoted.join(", "),
            REQUIRED_FILES.join(", ")
        ));
    }

    if !withdrawn.is_empty() {
        faults.push(format!(
            "PUBLISHABLE names {} but Cargo will not publish it — the crate has gained a `publish \
             = false`, or the name here is stale.",
            withdrawn.join(", ")
        ));
    }

    if !faults.is_empty() {
        bail!(
            "the publishable set has drifted from the manifests. {}",
            faults.join(" ")
        );
    }

    writeln!(
        out,
        "publishable set agrees with the manifests: {}",
        PUBLISHABLE.join(", ")
    )
    .context(REPORTING)
}

/// The workflow that publishes on a tag, relative to the workspace root.
///
/// Read, never written: it is a protected file, applied by the owner.
const RELEASE_WORKFLOW: &str = ".github/workflows/release.yml";

/// The release workflow names exactly [`PUBLISHABLE`], in both of its lists.
///
/// # Why a half-updated workflow is worse than a stale one
///
/// The workflow publishes every crate in one `cargo publish -p … -p …`, which
/// orders packages by their non-dev edges, optional ones included, and waits
/// for each to reach the index. An adapter whose optional `sync` feature names
/// `happenstance-sync` cannot publish until `happenstance-sync` is in the
/// index. A tag cut with a workflow that does not list it publishes the
/// crates ahead of the first adapter, then fails on that adapter: a
/// half-published release, which can be yanked but not undone. `reconcile`
/// holds the list to the manifests; nothing held the workflow to the list
/// until this.
///
/// Called last in [`run`], so the other packaging checks still report while
/// this one is red.
///
/// # Errors
///
/// Returns an error if the workflow cannot be read, if standard output cannot
/// be written, or if [`release_workflow_problems`] or
/// [`release_order_problem`] reports anything. The message names the lines to
/// add.
fn release_workflow_names_the_publishable_set(out: &mut impl Write) -> Result<()> {
    let root = crate::spec_trace::workspace_root()?;
    let workflow = std::fs::read_to_string(root.join(RELEASE_WORKFLOW))
        .with_context(|| format!("reading {RELEASE_WORKFLOW}"))?;

    let problems = release_workflow_problems(&workflow, PUBLISHABLE);
    if !problems.is_empty() {
        for problem in &problems {
            writeln!(out, "  {problem}").context(REPORTING)?;
        }
        bail!(
            "{RELEASE_WORKFLOW} does not publish what PUBLISHABLE names. It is a protected \
             file, so the owner applies the lines above; until then, a tag would publish part \
             of the release and fail on the first crate whose dependency it left out."
        );
    }

    if let Some(problem) = release_order_problem(&workflow) {
        bail!(problem);
    }

    writeln!(
        out,
        "{RELEASE_WORKFLOW} names the publishable set in both of its lists, and reads the \
         release notes before it publishes"
    )
    .context(REPORTING)
}

/// Everything wrong with how `workflow` names `publishable`: the `CRATES:`
/// folded block the version check reads, and the `-p` flags of the
/// `cargo publish` run.
///
/// # The subset of YAML this models
///
/// The `CRATES: >-` key, followed by the lines indented deeper than it, each a
/// run of whitespace-separated names. The line that starts `cargo publish`,
/// followed by the lines that start `-p` or `--`, each name the word after a
/// `-p`. Anything else in the file is not read. A block this cannot find is a
/// problem, never an empty list that agrees with nothing.
fn release_workflow_problems(workflow: &str, publishable: &[&str]) -> Vec<String> {
    let lines: Vec<&str> = workflow.lines().collect();
    let mut problems = Vec::new();

    match crates_block(&lines) {
        Some((names, indent)) => problems.extend(list_problems(
            "the `CRATES:` list of the version check",
            &names,
            publishable,
            |missing| format!("{indent}{}", missing.join(" ")),
        )),
        None => problems.push(format!(
            "{RELEASE_WORKFLOW} has no `CRATES: >-` block, so the tag's version check reads no \
             crate."
        )),
    }

    match publish_block(&lines) {
        Some((names, indent)) => problems.extend(list_problems(
            "the `cargo publish` run",
            &names,
            publishable,
            |missing| {
                let flags: Vec<String> = missing.iter().map(|name| format!("-p {name}")).collect();
                format!("{indent}{}", flags.join(" "))
            },
        )),
        None => problems.push(format!(
            "{RELEASE_WORKFLOW} has no `cargo publish` line, so a tag publishes no crate."
        )),
    }

    problems
}

/// The script that prints a tag's changelog section, and fails without one.
const NOTES_SCRIPT: &str = "scripts/release-notes.sh";

/// The script that leaves out of a `cargo publish` the crates already uploaded.
/// It is the line above the command, which it takes as its arguments.
const RESUME_SCRIPT: &str = "scripts/publish-remaining.sh";

/// What is wrong when `workflow` publishes before it has read the tag's
/// release notes, or publishes in a way that cannot be run again.
///
/// A publish cannot be undone, so a tag whose changelog is still headed
/// `[Unreleased]` has to fail before it (#581). Reading them again afterwards,
/// to write the GitHub release, is expected and is not looked at. Comments do
/// not count. A workflow with no `cargo publish` line is
/// [`release_workflow_problems`]' to report.
fn release_order_problem(workflow: &str) -> Option<String> {
    let before_publish = workflow
        .lines()
        .map(str::trim_start)
        .take_while(|line| !line.starts_with("cargo publish"));
    let mut reads_notes = false;
    let mut last = "";
    for line in before_publish {
        reads_notes |= !line.starts_with('#') && line.contains(NOTES_SCRIPT);
        last = line;
    }

    if !reads_notes {
        return Some(format!(
            "{RELEASE_WORKFLOW} does not run `{NOTES_SCRIPT}` before `cargo publish`, so a tag \
             with no changelog section publishes every crate and then fails."
        ));
    }
    if !last.starts_with(RESUME_SCRIPT) {
        return Some(format!(
            "{RELEASE_WORKFLOW} does not run `cargo publish` through `{RESUME_SCRIPT}`, so a \
             publish that stops halfway cannot be finished by running it again."
        ));
    }
    None
}

/// The names under `CRATES: >-`, and the indentation of its last line.
fn crates_block(lines: &[&str]) -> Option<(Vec<String>, String)> {
    let at = lines.iter().position(|l| l.trim() == "CRATES: >-")?;
    let key_indent = indentation(lines.get(at)?).len();
    let mut names = Vec::new();
    let mut indent = String::new();
    for line in lines.iter().skip(at + 1) {
        if line.trim().is_empty() || indentation(line).len() <= key_indent {
            break;
        }
        indentation(line).clone_into(&mut indent);
        names.extend(line.split_whitespace().map(str::to_owned));
    }
    Some((names, indent))
}

/// The names after each `-p` of the `cargo publish` run, and the indentation
/// of its last line.
fn publish_block(lines: &[&str]) -> Option<(Vec<String>, String)> {
    let at = lines
        .iter()
        .position(|l| l.trim_start().starts_with("cargo publish"))?;
    let mut names = Vec::new();
    let mut indent = String::new();
    for (offset, line) in lines.iter().skip(at).enumerate() {
        let trimmed = line.trim_start();
        if offset > 0 && !(trimmed.starts_with("-p") || trimmed.starts_with("--")) {
            break;
        }
        indentation(line).clone_into(&mut indent);
        let mut words = trimmed.split_whitespace();
        while let Some(word) = words.next() {
            if word == "-p"
                && let Some(name) = words.next()
            {
                names.push(name.to_owned());
            }
        }
    }
    Some((names, indent))
}

/// The leading whitespace of `line`. `trim_start` returns a suffix of `line`,
/// so the strip always succeeds and the default is never taken.
fn indentation(line: &str) -> &str {
    line.strip_suffix(line.trim_start()).unwrap_or_default()
}

/// The disagreement between one list of the workflow and `publishable`: what
/// to add, as the line `render` spells, and what to remove.
fn list_problems(
    which: &str,
    found: &[String],
    publishable: &[&str],
    render: impl Fn(&[&str]) -> String,
) -> Vec<String> {
    let missing: Vec<&str> = publishable
        .iter()
        .copied()
        .filter(|name| !found.iter().any(|f| f == name))
        .collect();
    let extra: Vec<&str> = found
        .iter()
        .map(String::as_str)
        .filter(|name| !publishable.contains(name))
        .collect();

    let mut problems = Vec::new();
    if !missing.is_empty() {
        problems.push(format!(
            "{RELEASE_WORKFLOW}: {which} leaves out {}. Add this line at the end of it:\n{}",
            missing.join(", "),
            render(&missing)
        ));
    }
    if !extra.is_empty() {
        problems.push(format!(
            "{RELEASE_WORKFLOW}: {which} names {}, which PUBLISHABLE does not. Remove it, or add \
             it to PUBLISHABLE with its licences and README.",
            extra.join(", ")
        ));
    }
    problems
}

/// The crate whose dev-dependency lines [`testkit_dev_dependencies_are_versionless`]
/// reads.
const TESTKIT: &str = "happenstance-testkit";

/// The workspace manifest, relative to the workspace root.
const WORKSPACE_MANIFEST: &str = "Cargo.toml";

/// ADR-0057: every publishable crate reaches `happenstance-testkit` by path and
/// with no version requirement, whether it spells the line itself or inherits
/// the root `[workspace.dependencies]` entry.
///
/// Reads [`PUBLISHABLE`] rather than the derived set, which is safe only
/// because [`run`] calls it after [`reconcile`] has proved the two agree. Each
/// crate's manifest is `crates/<name>/Cargo.toml`, which is where every member
/// of the set lives; a name with no manifest there is an error rather than a
/// skip, so a crate moved elsewhere cannot leave this step passing over nothing.
///
/// # Errors
///
/// Returns an error if a manifest cannot be read, or if
/// [`testkit_line_problems`] reports anything for any publishable crate, or if
/// `out` cannot be written.
fn testkit_dev_dependencies_are_versionless(out: &mut impl Write) -> Result<()> {
    let root = crate::spec_trace::workspace_root()?;
    let read = |rel: &str| {
        std::fs::read_to_string(root.join(rel)).with_context(|| format!("reading {rel}"))
    };

    let workspace = read(WORKSPACE_MANIFEST)?;
    let mut problems = Vec::new();
    for name in PUBLISHABLE {
        let rel = format!("crates/{name}/Cargo.toml");
        problems.extend(testkit_line_problems(&rel, &read(&rel)?, &workspace));
    }

    if !problems.is_empty() {
        for problem in &problems {
            writeln!(out, "  {problem}").context(REPORTING)?;
        }
        bail!(
            "{} testkit dev-dependency line(s) carry a version requirement (ADR-0057). A \
             versioned dev-dependency must resolve from the registry at `cargo package`, so the \
             crate cannot publish until that testkit version is live — for a dependency no \
             consumer of it ever sees. Reach the testkit by `path` alone, or inherit a root entry \
             that carries no `version`.",
            problems.len()
        );
    }

    writeln!(
        out,
        "no publishable crate's {TESTKIT} dev-dependency carries a version requirement (ADR-0057)"
    )
    .context(REPORTING)
}

/// Everything wrong with how `manifest` (at `rel`) spells its
/// `happenstance-testkit` dependency, resolving an inherited line against
/// `workspace`'s root entry. Empty when the crate has no such line, which is
/// the testkit's own case.
///
/// # The subset of TOML this models
///
/// The key must open a line, spelled `happenstance-testkit = …` (a bare string
/// or an inline table, which may run over several lines until its braces close)
/// or dotted, `happenstance-testkit.key = …`, on as many lines as it takes. A
/// `#` comment is removed before anything is read, so the manifests' prose,
/// which names the testkit and its version while explaining how it is spelled,
/// is never mistaken for a key.
///
/// # What this does not verify
///
/// * **The table spelling**, `[dev-dependencies.happenstance-testkit]`, and a
///   **renamed** dependency, `testkit = { package = "happenstance-testkit", … }`.
///   Both are reported as unmodelled rather than passed, because a check that
///   approves syntax it cannot read is the decorative kind. A quoted key,
///   `"happenstance-testkit" = …`, is read like the bare one.
/// * **A `#` inside a string value.** No dependency line in this workspace
///   carries one; one that did would be cut short at it.
/// * **A non-dev dependency on the testkit.** Only `[dev-dependencies]` and
///   `[target.<cfg>.dev-dependencies]` are read ([`dev_sections_only`]), which
///   is ADR-0057's scope: it frees the release order from a dependency no
///   consumer sees. A normal dependency is one every consumer sees, so it has to
///   carry a version and resolve from the registry, and that is
///   `happenstance-sync-testkit`'s edge (`RuleOutcome`, `block_on`). Every
///   section was read until that crate was published, and the line it needs
///   was refused. A table header naming the testkit is still reported from any
///   section, so the unmodelled spelling cannot hide in a normal one.
fn testkit_line_problems(rel: &str, manifest: &str, workspace: &str) -> Vec<String> {
    let entry = match dependency_entry(&dev_sections_only(manifest), TESTKIT) {
        Ok(Some(entry)) => entry,
        Ok(None) => return Vec::new(),
        Err(problem) => return vec![format!("{rel} — {problem} (ADR-0057).")],
    };

    let mut problems = Vec::new();
    if entry.names_key("workspace") {
        match dependency_entry(workspace, TESTKIT) {
            Ok(Some(root)) if root.carries_version() => problems.push(format!(
                "{rel}:{} inherits {TESTKIT} from {WORKSPACE_MANIFEST}:{}, which carries a \
                 version requirement (ADR-0057).",
                entry.line, root.line
            )),
            Ok(Some(root)) if !root.names_key("path") => problems.push(format!(
                "{rel}:{} inherits {TESTKIT} from {WORKSPACE_MANIFEST}:{}, which does not reach \
                 it by `path` (ADR-0057).",
                entry.line, root.line
            )),
            Ok(Some(_)) => {}
            Ok(None) => problems.push(format!(
                "{rel}:{} inherits {TESTKIT}, and {WORKSPACE_MANIFEST} declares no such entry \
                 (ADR-0057).",
                entry.line
            )),
            Err(problem) => problems.push(format!("{WORKSPACE_MANIFEST} — {problem} (ADR-0057).")),
        }
        if entry.names_key("version") {
            problems.push(format!(
                "{rel}:{} states a version requirement beside `workspace = true` (ADR-0057).",
                entry.line
            ));
        }
        return problems;
    }

    if entry.carries_version() {
        problems.push(format!(
            "{rel}:{} states a version requirement on {TESTKIT} (ADR-0057).",
            entry.line
        ));
    }
    if !entry.names_key("path") {
        problems.push(format!(
            "{rel}:{} does not reach {TESTKIT} by `path`, so Cargo cannot strip it from the \
             packaged manifest (ADR-0057).",
            entry.line
        ));
    }
    problems
}

/// One dependency's declaration, gathered from however many lines it spans.
#[derive(Debug)]
struct DependencyEntry {
    /// The 1-based line the declaration opens on.
    line: usize,
    /// The value, as `key = value` pairs for a dotted or inline-table spelling
    /// or as the bare string for `name = "…"`, comments removed.
    body: String,
}

impl DependencyEntry {
    /// Whether `key` appears as a key — a whole word followed by `=` — rather
    /// than as a substring of a value or of another key.
    fn names_key(&self, key: &str) -> bool {
        let bytes = self.body.as_bytes();
        self.body.match_indices(key).any(|(at, _)| {
            let before = at
                .checked_sub(1)
                .and_then(|i| bytes.get(i))
                .is_none_or(|b| !(b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_'));
            let after = self.body[at + key.len()..].trim_start().starts_with('=');
            before && after
        })
    }

    /// Whether this declaration asks the registry for a version: a `version`
    /// key, or the bare-string spelling, which is nothing but a version.
    fn carries_version(&self) -> bool {
        self.names_key("version") || self.body.trim_start().starts_with('"')
    }
}

/// `manifest` with every line outside a dev-dependency section blanked, so the
/// line numbers [`dependency_entry`] reports still name the real line.
///
/// Section headers are kept whatever they name: the table spelling of the
/// testkit is reported as unmodelled from any section rather than passed.
fn dev_sections_only(manifest: &str) -> String {
    let mut in_dev = false;
    let mut kept: Vec<&str> = Vec::new();
    for line in manifest.lines() {
        let code = uncommented(line).trim();
        if code.starts_with('[') {
            in_dev = is_dev_dependency_section(code);
            kept.push(line);
        } else {
            kept.push(if in_dev { line } else { "" });
        }
    }
    kept.join("\n")
}

/// Whether `header` opens `[dev-dependencies]`, a target-scoped
/// `[target.<cfg>.dev-dependencies]`, or a table inside either. An array
/// table (`[[test]]`) is never one.
fn is_dev_dependency_section(header: &str) -> bool {
    if header.starts_with("[[") {
        return false;
    }
    let name = header
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim()
        .replace("dev_dependencies", "dev-dependencies");
    name == "dev-dependencies"
        || name.starts_with("dev-dependencies.")
        || (name.starts_with("target.")
            && (name.ends_with(".dev-dependencies") || name.contains(".dev-dependencies.")))
}

/// `text` with its `#` comment removed.
fn uncommented(text: &str) -> &str {
    text.split_once('#').map_or(text, |(code, _)| code)
}

/// The declaration of dependency `name` in `manifest`, `None` when there is
/// none, or a description of a spelling this does not model.
///
/// See [`testkit_line_problems`] for the subset of TOML read and its limits.
fn dependency_entry(manifest: &str, name: &str) -> Result<Option<DependencyEntry>, String> {
    let lines: Vec<&str> = manifest.lines().map(uncommented).collect();
    let mut first = None;
    let mut body = String::new();
    let mut index = 0;

    while index < lines.len() {
        let line = lines[index].trim();
        index += 1;
        let opened = index;

        // `[profile.<name>.package.<name>]` tunes a build. It declares nothing.
        if line.starts_with('[')
            && !line.starts_with("[profile.")
            && line.trim_end_matches(']').ends_with(&format!(".{name}"))
        {
            return Err(format!(
                "declares {name} as a table (`{line}`), a spelling this check does not read"
            ));
        }
        let unspaced: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        if unspaced.contains(&format!("package=\"{name}\"")) {
            return Err(format!(
                "renames {name} (`{line}`), a spelling this check does not read"
            ));
        }
        let quoted = format!("\"{name}\"");
        let Some(rest) = line
            .strip_prefix(quoted.as_str())
            .or_else(|| line.strip_prefix(name))
        else {
            continue;
        };
        let value = if let Some(dotted) = rest.strip_prefix('.') {
            dotted.to_owned()
        } else if let Some(value) = rest.trim_start().strip_prefix('=') {
            // An inline table may run on until its braces balance.
            let mut value = value.to_owned();
            let depth = |text: &str| text.matches('{').count().cmp(&text.matches('}').count());
            while depth(&value).is_gt() && index < lines.len() {
                value.push(' ');
                value.push_str(lines[index].trim());
                index += 1;
            }
            value
        } else {
            continue;
        };

        first.get_or_insert(opened);
        body.push_str(value.trim());
        body.push(' ');
    }

    Ok(first.map(|line| DependencyEntry { line, body }))
}

/// The workspace members Cargo would publish, according to Cargo.
///
/// # Errors
///
/// Returns an error if `cargo metadata` cannot be run, fails, or emits something
/// other than the shape `--format-version 1` promises.
fn publishable_members() -> Result<BTreeSet<String>> {
    let output = Command::new("cargo")
        .args(["metadata", "--format-version", "1", "--no-deps", "--locked"])
        .output()
        .context("failed to launch `cargo metadata`")?;

    if !output.status.success() {
        bail!(
            "`cargo metadata --no-deps` failed:\n{}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }

    let json = String::from_utf8(output.stdout).context("`cargo metadata` emitted non-UTF-8")?;
    scan_publishable(&json)
}

/// Reads the name and `publish` field of every workspace member out of
/// `cargo metadata --format-version 1 --no-deps` output.
///
/// # Errors
///
/// Returns an error if the JSON is malformed, if a package carries no `name` or
/// no `publish`, or if `publish` holds a value this does not recognise. All
/// three are "the schema moved", and a gate that guessed at the new shape would
/// be worse than one that stops.
fn scan_publishable(json: &str) -> Result<BTreeSet<String>> {
    // Depth counts `{` and `[` alike, so the root object is 1, the `packages`
    // array is 2 and a package object is 3. Confining the scan to that one depth
    // inside that one array is what makes it safe: every dependency entry has a
    // `name` too, and `[workspace.metadata]` is arbitrary user JSON that may
    // contain any key at any depth.
    const PACKAGES_DEPTH: usize = 2;
    const FIELD_DEPTH: usize = PACKAGES_DEPTH + 1;

    let bytes = json.as_bytes();
    let mut publishable = BTreeSet::new();
    let mut depth = 0_usize;
    let mut in_packages = false;
    let mut name: Option<&str> = None;
    let mut publishes: Option<bool> = None;
    let mut i = 0_usize;

    while let Some(&byte) = bytes.get(i) {
        match byte {
            b'"' => {
                let (text, after) = read_string(json, i)?;
                i = after;
                if let Some(value) = value_index(bytes, after) {
                    if depth == 1 && text == "packages" {
                        in_packages = true;
                    } else if in_packages && depth == FIELD_DEPTH {
                        match text {
                            "name" => name = Some(read_string(json, value)?.0),
                            "publish" => publishes = Some(publishes_somewhere(bytes, value)?),
                            _ => {}
                        }
                    }
                }
            }
            b'{' => {
                depth += 1;
                if in_packages && depth == FIELD_DEPTH {
                    name = None;
                    publishes = None;
                }
                i += 1;
            }
            b'[' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                if in_packages && depth == FIELD_DEPTH {
                    let (Some(package), Some(ships)) = (name, publishes) else {
                        bail!(
                            "`cargo metadata` emitted a package with no `name` or no `publish` \
                             field; the --format-version 1 schema has changed"
                        );
                    };
                    if ships {
                        publishable.insert(package.to_owned());
                    }
                }
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b']' => {
                if depth == PACKAGES_DEPTH {
                    in_packages = false;
                }
                depth = depth.saturating_sub(1);
                i += 1;
            }
            _ => i += 1,
        }
    }

    if publishable.is_empty() {
        bail!("`cargo metadata` reported no publishable workspace member, which cannot be true");
    }

    Ok(publishable)
}

/// Whether a `publish` value means the crate reaches a registry at all.
///
/// Cargo does not round-trip the manifest's boolean: `publish = false` arrives
/// as `[]`, an unrestricted crate as `null`, and `publish = ["some-registry"]`
/// as itself. An allow-list counts as published here — it ships to a named
/// registry rather than crates.io, and a consumer there unpacks the same tarball
/// and finds the same missing licence.
///
/// # Errors
///
/// Returns an error on any other value, rather than guessing.
fn publishes_somewhere(bytes: &[u8], value: usize) -> Result<bool> {
    match bytes.get(value) {
        Some(b'n') => Ok(true),
        Some(b'[') => Ok(bytes.get(skip_ws(bytes, value + 1)) != Some(&b']')),
        other => bail!(
            "`cargo metadata` gave a `publish` value starting with {:?}, which is neither `null` \
             nor an array",
            other.map(|b| char::from(*b))
        ),
    }
}

/// Reads the JSON string starting at `start`, which must index a `"`, returning
/// its *undecoded* contents and the index just past the closing quote.
///
/// Undecoded is deliberate. The only strings compared against anything are
/// object keys and Cargo package names, and neither can hold an escape — a
/// package name is `[A-Za-z0-9_-]+`. The escape handling exists only so that a
/// `\"` inside some other value is not mistaken for the terminator, which on
/// Windows matters immediately: manifest paths arrive as `D:\\repos\\…`.
///
/// # Errors
///
/// Returns an error if the string never terminates.
fn read_string(json: &str, start: usize) -> Result<(&str, usize)> {
    let bytes = json.as_bytes();
    let mut i = start + 1;

    while let Some(&byte) = bytes.get(i) {
        match byte {
            b'\\' => i += 2,
            b'"' => {
                let text = json
                    .get(start + 1..i)
                    .context("`cargo metadata` emitted a string split across a char boundary")?;
                return Ok((text, i + 1));
            }
            _ => i += 1,
        }
    }

    bail!("`cargo metadata` emitted an unterminated JSON string")
}

/// The index of the value belonging to a key that ended at `after_key`, or
/// `None` when the string was not a key at all.
///
/// The scanner cannot tell a key from a string value by looking at it, so it
/// looks at what follows: only a key is followed by a colon.
fn value_index(bytes: &[u8], after_key: usize) -> Option<usize> {
    let colon = skip_ws(bytes, after_key);
    if bytes.get(colon) == Some(&b':') {
        Some(skip_ws(bytes, colon + 1))
    } else {
        None
    }
}

/// The first index at or after `i` that is not JSON whitespace.
fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while matches!(bytes.get(i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        i += 1;
    }
    i
}

/// The context a refused write of this step's report carries.
const REPORTING: &str = "writing package-check's report";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec_trace::workspace_root;

    /// Each crate packages its own copy of both licences, because Cargo does
    /// not follow a path outside the package, and a copy can be edited alone.
    #[test]
    fn every_published_crate_carries_the_root_licence_texts() -> Result<()> {
        let root = workspace_root()?;
        for name in PUBLISHABLE {
            for licence in ["LICENSE-MIT", "LICENSE-APACHE"] {
                let copy = std::fs::read(root.join("crates").join(name).join(licence))?;
                let original = std::fs::read(root.join(licence))?;
                assert!(copy == original, "{name}/{licence} is not the root's text");
            }
        }
        Ok(())
    }

    /// A bare `rust` fence says its example compiles. Only a crate that mounts
    /// its README as a doctest has anything to hold that.
    #[test]
    fn no_published_readme_shows_an_example_nothing_compiles() -> Result<()> {
        let root = workspace_root()?;
        for name in PUBLISHABLE {
            let dir = root.join("crates").join(name);
            let lib = std::fs::read_to_string(dir.join("src/lib.rs"))?;
            if lib.contains("include_str!(\"../README.md\")") {
                continue;
            }
            let readme = std::fs::read_to_string(dir.join("README.md"))?;
            assert!(
                !readme.lines().any(|line| line.trim_end() == "```rust"),
                "{name}/README.md: mark the fence `rust,ignore`, or doctest the README"
            );
        }
        Ok(())
    }

    /// Metadata shaped like Cargo's, carrying every trap the scanner has to
    /// survive: the three `publish` spellings, a dependency entry whose `name`
    /// sits deeper than a package's, a workspace `metadata` object holding a
    /// decoy `packages` array, a Windows path full of escaped backslashes, and a
    /// string value containing braces and an escaped quote.
    const METADATA: &str = r#"{"packages":[
        {"name":"unrestricted","dependencies":[{"name":"a-dependency","publish":null}],
         "manifest_path":"D:\\repos\\happenstance\\crates\\unrestricted\\Cargo.toml",
         "description":"braces {} and a \" quote","publish":null},
        {"name":"withheld","publish":[]},
        {"name":"allow-listed","publish":["internal-registry"]}
    ],"metadata":{"packages":[{"name":"decoy","publish":null}]},"version":1}"#;

    /// `publish = false` reaches the JSON as `[]`, not as `false`; a registry
    /// allow-list is still publication and still needs the licences.
    #[test]
    fn reads_every_publish_spelling() {
        let found = scan_publishable(METADATA).expect("the fixture is well-formed metadata");

        assert!(found.contains("unrestricted"), "`null` means publishable");
        assert!(found.contains("allow-listed"), "an allow-list publishes");
        assert!(!found.contains("withheld"), "`[]` is `publish = false`");
    }

    /// Only names at package depth inside the real `packages` array count.
    #[test]
    fn ignores_names_that_are_not_workspace_members() {
        let found = scan_publishable(METADATA).expect("the fixture is well-formed metadata");

        assert!(
            !found.contains("a-dependency"),
            "that is a dependency entry"
        );
        assert!(!found.contains("decoy"), "that is workspace metadata");
        assert_eq!(found.len(), 2);
    }

    /// A root `[workspace.dependencies]` shaped like this workspace's after
    /// ADR-0057, with the prose that names the testkit's version in a comment.
    const ROOT_PATH_ONLY: &str = "[workspace.dependencies]\n\
        # happenstance-testkit = { version = \"0.2.0\" } was the old spelling\n\
        happenstance-testkit = { path = \"crates/happenstance-testkit\" }\n";

    /// The same root as it stood before ADR-0057 was executed.
    const ROOT_VERSIONED: &str = "[workspace.dependencies]\n\
        happenstance-testkit = { version = \"0.3.2\", path = \"crates/happenstance-testkit\" }\n";

    fn problems(manifest: &str, root: &str) -> Vec<String> {
        testkit_line_problems("crates/adapter/Cargo.toml", manifest, root)
    }

    /// The four spellings this workspace uses today pass against the root it
    /// has today, and a manifest that never names the testkit has nothing to say.
    #[test]
    fn the_spellings_this_workspace_uses_are_versionless() {
        for good in [
            "[dev-dependencies]\nhappenstance-testkit.workspace = true\n",
            "[dev-dependencies]\nhappenstance-testkit = { workspace = true, features = [\"proptest\"] }\n",
            "[dev-dependencies]\nhappenstance-testkit = { path = \"../happenstance-testkit\", features = [\"proptest\"] }\n",
            "[dev-dependencies]\nhappenstance-testkit = {\n    workspace = true,\n    features = [\"proptest\"],\n}\n",
            "[package]\nname = \"happenstance-testkit\"\n# happenstance-testkit = \"0.3\" in prose\n",
        ] {
            assert_eq!(
                problems(good, ROOT_PATH_ONLY),
                Vec::<String>::new(),
                "{good}"
            );
        }
    }

    /// RS-81-5's negative control: each spelling that reintroduces the
    /// publish-order coupling is refused. The first two are
    /// `happenstance-postgres`'s and `happenstance-cloudflare`'s lines as they
    /// stood before ADR-0057, against the root as it stood then.
    #[test]
    fn every_spelling_that_carries_a_version_is_refused() {
        for (wrong, root) in [
            (
                "[dev-dependencies]\nhappenstance-testkit = { workspace = true, features = [\"proptest\"] }\n",
                ROOT_VERSIONED,
            ),
            (
                "[dev-dependencies]\nhappenstance-testkit.workspace = true\n",
                ROOT_VERSIONED,
            ),
            (
                "[dev-dependencies]\nhappenstance-testkit = { version = \"0.4.0\", path = \"../happenstance-testkit\" }\n",
                ROOT_PATH_ONLY,
            ),
            (
                "[dev-dependencies]\nhappenstance-testkit = \"=0.4.0\"\n",
                ROOT_PATH_ONLY,
            ),
            (
                "[dev-dependencies]\nhappenstance-testkit = {\n    path = \"../happenstance-testkit\",\n    version = \"0.4\",\n}\n",
                ROOT_PATH_ONLY,
            ),
            (
                "[dev-dependencies]\nhappenstance-testkit.path = \"../happenstance-testkit\"\nhappenstance-testkit.version = \"0.4\"\n",
                ROOT_PATH_ONLY,
            ),
            (
                "[dev-dependencies]\nhappenstance-testkit = { workspace = true, version = \"0.4\" }\n",
                ROOT_PATH_ONLY,
            ),
        ] {
            assert!(!problems(wrong, root).is_empty(), "accepted: {wrong}");
        }
    }

    /// A line with neither a path nor a version is not versionless in the
    /// sense that matters — Cargo would look for it on the registry — and an
    /// inherited line with no root entry to inherit from is refused, not passed.
    #[test]
    fn a_line_that_reaches_the_testkit_by_no_path_is_refused() {
        let unreachable =
            "[dev-dependencies]\nhappenstance-testkit = { features = [\"proptest\"] }\n";
        assert!(!problems(unreachable, ROOT_PATH_ONLY).is_empty());

        let inherits = "[dev-dependencies]\nhappenstance-testkit.workspace = true\n";
        assert!(!problems(inherits, "[workspace.dependencies]\n").is_empty());
    }

    /// The documented blind spot, asserted: the table spelling is reported as
    /// unmodelled, never passed.
    #[test]
    fn the_table_spelling_is_reported_rather_than_passed() {
        let table = "[dev-dependencies.happenstance-testkit]\npath = \"../happenstance-testkit\"\n";
        let found = problems(table, ROOT_PATH_ONLY);
        assert!(
            found.iter().any(|p| p.contains("does not read")),
            "{found:?}"
        );
    }

    /// A profile override names a package and declares no dependency, so the
    /// root's one for the testkit (#675) is not the table spelling. The table
    /// beside it still is.
    #[test]
    fn a_profile_override_is_not_a_declaration() {
        let inherits = "[dev-dependencies]\nhappenstance-testkit.workspace = true\n";
        let profile =
            "\n[profile.dev.package.happenstance-testkit]\ndebug = \"line-tables-only\"\n";
        let root = format!("{ROOT_PATH_ONLY}{profile}");
        assert_eq!(problems(inherits, &root), Vec::<String>::new());

        let table = "[workspace.dependencies.happenstance-testkit]\npath = \"crates/x\"\n";
        let root = format!("{table}{profile}");
        assert!(!problems(inherits, &root).is_empty());
    }

    /// A renamed dependency hides the testkit behind another key, so it is
    /// reported rather than read as "no testkit here".
    #[test]
    fn a_renamed_testkit_is_reported_rather_than_passed() {
        for renamed in [
            "[dev-dependencies]
testkit = { package = \"happenstance-testkit\", version = \"0.4\", path = \"../happenstance-testkit\" }
",
            "[dev-dependencies]
testkit = { path = \"../happenstance-testkit\",
  package = \"happenstance-testkit\" }
",
        ] {
            let found = problems(renamed, ROOT_PATH_ONLY);
            assert!(
                found.iter().any(|p| p.contains("renames")),
                "{renamed:?}: {found:?}"
            );
        }
    }

    /// A quoted key is the same key, so a versioned one is refused like the
    /// bare spelling.
    #[test]
    fn a_quoted_key_is_read_like_the_bare_one() {
        let quoted = "[dev-dependencies]
\"happenstance-testkit\" = { version = \"0.4\", path = \"../happenstance-testkit\" }
";
        let found = problems(quoted, ROOT_PATH_ONLY);
        assert!(
            found.iter().any(|p| p.contains("Cargo.toml:2")),
            "{found:?}"
        );
    }

    /// The failure names the line, so the message is actionable.
    #[test]
    fn a_refusal_names_the_line_it_refused() {
        let manifest =
            "[package]\nname = \"adapter\"\n\n[dev-dependencies]\nhappenstance-testkit = \"0.4\"\n";
        let found = problems(manifest, ROOT_PATH_ONLY);
        assert!(
            found.iter().any(|p| p.contains("Cargo.toml:5")),
            "{found:?}"
        );
    }

    /// `happenstance-sync-testkit` is a published crate whose *normal* edge into
    /// the testkit carries a version, because a published crate's normal
    /// dependency has to. ADR-0057 is about dev-dependencies, so that line is
    /// not this check's to refuse; the every-section reader refused it.
    #[test]
    fn a_versioned_normal_testkit_dependency_is_not_a_dev_dependency_problem() {
        let manifest = "[dependencies]\n\
            happenstance-testkit = { version = \"0.4.3\", path = \"../happenstance-testkit\" }\n\
            \n\
            [target.'cfg(not(target_arch = \"wasm32\"))'.dev-dependencies]\n\
            tokio = { workspace = true }\n";
        assert_eq!(problems(manifest, ROOT_PATH_ONLY), Vec::<String>::new());
    }

    /// Narrowing to dev sections must keep the target-scoped spelling, which
    /// is how a wasm32-only dev-dependency is written in this workspace. A
    /// reader that knew only `[dev-dependencies]` would pass this.
    #[test]
    fn a_versioned_target_dev_dependency_on_the_testkit_is_still_refused() {
        let manifest = "[dependencies]\n\
            bytes.workspace = true\n\
            \n\
            [target.'cfg(target_arch = \"wasm32\")'.dev-dependencies]\n\
            happenstance-testkit = { version = \"0.4\", path = \"../happenstance-testkit\" }\n";
        let found = problems(manifest, ROOT_PATH_ONLY);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found.iter().any(|p| p.contains("Cargo.toml:5")),
            "{found:?}"
        );
    }

    /// The nine crates, as the release workflow's fixtures below are checked
    /// against. Spelled here rather than read from [`PUBLISHABLE`], so these
    /// tests pin the parser rather than today's set.
    const NINE: [&str; 9] = [
        "happenstance-core",
        "happenstance",
        "happenstance-testkit",
        "happenstance-sqlite",
        "happenstance-cloudflare",
        "happenstance-postgres",
        "happenstance-neon",
        "happenstance-sync",
        "happenstance-sync-testkit",
    ];

    /// The two blocks of `.github/workflows/release.yml` this check reads, as
    /// they stood before the two sync crates were published.
    const RELEASE_SEVEN: &str = "\
      - name: The tag names the version every published crate carries
        env:
          CRATES: >-
            happenstance-core happenstance happenstance-testkit
            happenstance-sqlite happenstance-cloudflare
            happenstance-postgres happenstance-neon
        run: |
          want=\"${GITHUB_REF_NAME#v}\"

      - name: Publish
        env:
          CARGO_REGISTRY_TOKEN: ${{ steps.auth.outputs.token }}
        run: >-
          cargo publish --locked
          -p happenstance-core -p happenstance -p happenstance-testkit
          -p happenstance-sqlite -p happenstance-cloudflare
          -p happenstance-postgres -p happenstance-neon
";

    /// The base workflow is missing both new names from both lists, and the
    /// failure names each list, each name, and the line to add.
    #[test]
    fn the_seven_crate_workflow_is_refused_naming_both_lists() {
        let found = release_workflow_problems(RELEASE_SEVEN, &NINE);
        assert_eq!(found.len(), 2, "{found:?}");
        let crates = found
            .iter()
            .find(|p| p.contains("CRATES"))
            .expect("the CRATES list is reported");
        assert!(
            crates.contains("            happenstance-sync happenstance-sync-testkit"),
            "{crates}"
        );
        let publish = found
            .iter()
            .find(|p| p.contains("cargo publish"))
            .expect("the publish list is reported");
        assert!(
            publish.contains("          -p happenstance-sync -p happenstance-sync-testkit"),
            "{publish}"
        );
    }

    /// The workflow with both lines added passes.
    #[test]
    fn the_nine_crate_workflow_passes() {
        let nine = RELEASE_SEVEN
            .replace(
                "            happenstance-postgres happenstance-neon\n",
                "            happenstance-postgres happenstance-neon\n            happenstance-sync happenstance-sync-testkit\n",
            )
            .replace(
                "          -p happenstance-postgres -p happenstance-neon\n",
                "          -p happenstance-postgres -p happenstance-neon\n          -p happenstance-sync -p happenstance-sync-testkit\n",
            );
        assert_eq!(
            release_workflow_problems(&nine, &NINE),
            Vec::<String>::new()
        );
    }

    /// Updating the version check and forgetting the publish command is the
    /// half-published release this check exists for, so it names the `-p` list
    /// alone. A name the workflow publishes and `PUBLISHABLE` does not is
    /// reported too.
    #[test]
    fn a_workflow_updated_in_one_list_only_names_the_other() {
        let half = RELEASE_SEVEN.replace(
            "            happenstance-postgres happenstance-neon\n",
            "            happenstance-postgres happenstance-neon\n            happenstance-sync happenstance-sync-testkit\n",
        );
        let found = release_workflow_problems(&half, &NINE);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("cargo publish"), "{found:?}");

        let extra = release_workflow_problems(RELEASE_SEVEN, &NINE[..6]);
        assert!(
            extra.iter().any(|p| p.contains("happenstance-neon")),
            "{extra:?}"
        );
    }

    /// A workflow this check cannot find either block in is a failure, never
    /// an empty list that matches nothing.
    #[test]
    fn a_workflow_without_either_block_is_refused() {
        let found = release_workflow_problems("name: Release\n", &NINE);
        assert_eq!(found.len(), 2, "{found:?}");
    }

    /// The workflow of `0.8.0`: the notes are read only by the job that runs
    /// after the publish, and a comment above it names the script. Neither
    /// counts as reading them first (#581).
    #[test]
    fn a_workflow_that_reads_the_notes_after_publishing_is_refused() {
        let late = format!(
            "# scripts/release-notes.sh reads the changelog\n{RELEASE_SEVEN}\n{NOTES_STEP}"
        );
        let found = release_order_problem(&late).expect("the notes are read too late");
        assert!(found.contains("scripts/release-notes.sh"), "{found}");

        assert!(
            release_order_problem(RELEASE_SEVEN).is_some(),
            "a workflow that never reads the notes passed"
        );
    }

    /// The notes read before the publish, and again after it, pass, and the same
    /// workflow with a bare `cargo publish` does not: running that again fails
    /// on the first crate already uploaded (#581).
    #[test]
    fn a_workflow_publishes_after_the_notes_and_through_the_resume_script() {
        let bare = format!("{NOTES_STEP}\n{RELEASE_SEVEN}\n{NOTES_STEP}");
        let resumable = bare.replace(
            "          cargo publish",
            "          scripts/publish-remaining.sh \"${GITHUB_REF_NAME#v}\"\n          cargo publish",
        );
        assert_eq!(release_order_problem(&resumable), None);

        let found = release_order_problem(&bare).expect("the publish cannot be run again");
        assert!(found.contains("scripts/publish-remaining.sh"), "{found}");
    }

    /// The step that proves the tag has notes.
    const NOTES_STEP: &str = "\
      - name: The changelog has notes for the tag
        run: scripts/release-notes.sh \"$GITHUB_REF_NAME\" CHANGELOG.md > /dev/null
";

    /// A schema change must stop the gate rather than be guessed at.
    #[test]
    fn rejects_a_publish_value_it_does_not_understand() {
        let json = r#"{"packages":[{"name":"odd","publish":false}]}"#;

        let error = scan_publishable(json).expect_err("`false` is not a shape cargo emits");
        assert!(error.to_string().contains("publish"), "{error}");
    }

    /// The agreement line goes into the writer `reconcile` was handed, naming
    /// the publishable set in its authored order.
    #[test]
    fn reconcile_writes_its_agreement_into_the_writer() {
        let derived: BTreeSet<String> = PUBLISHABLE.iter().map(|n| (*n).to_owned()).collect();
        let mut out = Vec::new();
        reconcile(&mut out, &derived).expect("the declared set agrees with itself");
        assert_eq!(
            String::from_utf8(out).expect("the line is UTF-8"),
            format!(
                "publishable set agrees with the manifests: {}\n",
                PUBLISHABLE.join(", ")
            )
        );
    }

    /// A closed stdout is the error the step returns, not a panic in
    /// `println!` — on `reconcile`'s verdict and on the testkit check's.
    ///
    /// The wrong implementation it rejects drops a write's result and says
    /// `Ok` over a line nobody received.
    #[test]
    fn a_closed_stdout_is_returned_rather_than_panicking() {
        use crate::tests::ClosesAfter;

        let closed = || ClosesAfter {
            budget: 0,
            refused: 0,
        };
        let derived: BTreeSet<String> = PUBLISHABLE.iter().map(|n| (*n).to_owned()).collect();
        let mut agreement = closed();
        let reconciled = reconcile(&mut agreement, &derived).expect_err("stdout was closed");
        let mut versionless = closed();
        let testkit = testkit_dev_dependencies_are_versionless(&mut versionless)
            .expect_err("stdout was closed");

        for (err, pipe) in [(reconciled, agreement), (testkit, versionless)] {
            let refused = err
                .downcast_ref::<std::io::Error>()
                .unwrap_or_else(|| panic!("not a write failure: {err:#}"));
            assert_eq!(refused.kind(), std::io::ErrorKind::BrokenPipe);
            assert_eq!(pipe.refused, 1, "writing went on after a refused write");
        }
    }
}
