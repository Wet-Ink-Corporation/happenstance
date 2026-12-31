//! What this crate's sources and manifest may not carry.
//!
//! Two subjects: no body in `src/` stands in for work not done, and the
//! manifest spells its dev-dependencies and its `sync` dependency so that this
//! crate can be published on its own. What the front page *says*, and whether it
//! is true, is a reviewer's to check.
//!
//! It runs no query and opens no database. The sources are read with
//! [`include_str!`], so a marker reintroduced anywhere in `src/` fails a test
//! rather than waiting for a reader to notice.

/// Every module of the crate under test, by the path a reader would cite.
const SOURCES: [(&str, &str); 7] = [
    ("src/lib.rs", include_str!("../src/lib.rs")),
    ("src/connection.rs", include_str!("../src/connection.rs")),
    ("src/event_store.rs", include_str!("../src/event_store.rs")),
    (
        "src/ingest_spike.rs",
        include_str!("../src/ingest_spike.rs"),
    ),
    (
        "src/projection_store.rs",
        include_str!("../src/projection_store.rs"),
    ),
    ("src/query_sql.rs", include_str!("../src/query_sql.rs")),
    ("src/row.rs", include_str!("../src/row.rs")),
];

const LIB: &str = include_str!("../src/lib.rs");

/// This crate's own manifest, read for the dependencies it declares.
const MANIFEST: &str = include_str!("../Cargo.toml");

/// The lines of `source` that are code rather than comment.
///
/// A `todo!()` inside a doc comment is a sentence about history; a `todo!()` in
/// code is work not done. Only the second is a marker, and conflating them is
/// how a legitimate paragraph about what the crate used to be gets deleted to
/// satisfy a grep.
fn code_lines(source: &str) -> impl Iterator<Item = (usize, &str)> {
    source
        .lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line))
        .filter(|(_, line)| !line.trim_start().starts_with("//"))
}

/// The crate root carries no `#![allow(clippy::todo)]`.
///
/// `todo = "deny"` is workspace-wide and this crate opted out of it by name.
/// With the attribute gone the workspace lint covers the crate again with no
/// exception, which is the whole mechanism — `#![allow]` is silent in both
/// directions, so nothing but this assertion notices an attribute that has
/// outlived the bodies it was written for.
#[test]
fn the_scoped_allow_is_gone_from_the_crate_root() {
    assert!(
        !LIB.contains("allow(clippy::todo)"),
        "src/lib.rs still carries a scoped `#![allow(clippy::todo)]`; the \
         attribute and the last `todo!()` leave together"
    );
}

/// No `todo!()` invocation survives on any SQLite path.
#[test]
fn no_todo_macro_survives_in_the_crate() {
    for (path, source) in SOURCES {
        for (number, line) in code_lines(source) {
            assert!(
                !line.contains("todo!("),
                "{path}:{number} is still a `todo!()`: {}",
                line.trim()
            );
        }
    }
}

/// The name of the innermost function declared at or above `line`.
///
/// Keyed on the *declaration* rather than on a `{`-counting scan of the file: an
/// invocation's enclosing `fn` is the nearest `fn` above it in every shape this
/// crate writes, and a brace counter is a parser with the failure modes of one.
/// Returns `None` above the first function in the file, which is the honest
/// answer for a macro invocation at module scope and excuses nothing.
fn enclosing_fn(source: &str, line: usize) -> Option<&str> {
    let above: Vec<&str> = source.lines().take(line).collect();
    above.into_iter().rev().find_map(|candidate| {
        let mut rest = candidate.trim_start();
        for prefix in ["pub(crate) ", "pub ", "const ", "async ", "unsafe "] {
            rest = rest.strip_prefix(prefix).unwrap_or(rest);
        }
        let name = rest.strip_prefix("fn ")?;
        Some(
            name.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .next()
                .unwrap_or(name),
        )
    })
}

/// No `todo!()` synonym stands in for work not done.
///
/// `clippy::unimplemented` is **not** in the workspace lint table, so
/// `-D warnings` has nothing to fire on and a one-character rename defeats every
/// grep in the project. The one invocation this crate is allowed is named here
/// with its reason, so that a second one is a test failure rather than a
/// judgement call: `SqliteProjectionStore::probe_read_through` panics because
/// `READS_THROUGH_BATCH` is `false` and answering from committed state is what
/// PS-12 forbids — a contract-mandated panic on a path the suite never takes,
/// not a body someone has not written yet.
///
/// The excuse is keyed to that **function**, and the first spelling of it was
/// keyed to the file and to a substring of the file — `*permitted_path == path
/// && source.contains(reason)`. That excused every synonym anywhere in
/// `projection_store.rs`, because the reason string stays present in the file
/// wherever a second one is added, so the doc comment above claimed a guard the
/// code did not have. One invocation site is excused; a second anywhere else in
/// the same file fails.
#[test]
fn no_todo_synonym_stands_in_for_work_not_done() {
    const PERMITTED: [(&str, &str); 1] = [("src/projection_store.rs", "probe_read_through")];

    for (path, source) in SOURCES {
        for (number, line) in code_lines(source) {
            for marker in ["unimplemented!(", "unreachable!(", "not implemented"] {
                if !line.contains(marker) {
                    continue;
                }
                let excused = PERMITTED.iter().any(|(permitted_path, permitted_fn)| {
                    *permitted_path == path && enclosing_fn(source, number) == Some(*permitted_fn)
                });
                assert!(
                    excused,
                    "{path}:{number} stands in for work not done with `{marker}`: {}",
                    line.trim()
                );
            }
        }
    }
}

/// The workspace crates this manifest dev-depends on that must stay path-only.
///
/// `happenstance-testkit` for CF-32's release order, and
/// `happenstance-sync-testkit` for the same reason: a versioned dev-dependency
/// would make this crate's release wait on that one. The reasons are in
/// `Cargo.toml` beside the lines.
///
/// `happenstance-sync` was the third until #108 part E. It was here because it
/// was `publish = false` and unclaimed; it is published now, and this crate
/// reaches it through an optional **normal** dependency behind `sync`, which
/// has to carry a version and is held by
/// [`the_sync_dependency_is_optional_and_inherits_the_workspace_entry`].
const PATH_ONLY_DEV_DEPENDENCIES: [&str; 2] = ["happenstance-testkit", "happenstance-sync-testkit"];

/// The `name` dependency lines this manifest declares, with their line numbers.
///
/// Read from the **keys**, never from the file's prose: this manifest's comments
/// name `happenstance-testkit` five times while explaining how it is spelled, so
/// a whole-file `contains` answers a different question. Both TOML spellings of
/// one key are matched — `happenstance-testkit = { … }` and the dotted
/// `happenstance-testkit.workspace = true` — because they mean the same thing
/// and only one of them is written here today.
fn dependency_lines<'m>(manifest: &'m str, name: &str) -> Vec<(usize, &'m str)> {
    manifest
        .lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line.trim()))
        .filter(|(_, line)| {
            line.strip_prefix(name)
                .is_some_and(|rest| rest.starts_with(" =") || rest.starts_with('.'))
        })
        .collect()
}

/// What is wrong with how this manifest spells its `name` dev-dependency, if
/// anything. Written for the testkit, and the reasoning below is the testkit's;
/// `happenstance-sync-testkit` is held to the same three checks.
///
/// **A dev-dependency that carries a version requirement has to resolve from the
/// registry at publish time.** `happenstance-testkit` versions independently by
/// design — CF-32 `[FROZEN]` requires it to, so that adding a conformance rule
/// can be a minor bump — so a version requirement here means the next
/// `happenstance-sqlite` release cannot be published until the new testkit
/// version is live, for a dependency that never reaches a consumer of this
/// crate. Cargo strips a versionless dev-dependency from the published manifest
/// entirely, which is why the path-only spelling is the one that keeps the two
/// crates' release order free.
///
/// `{ workspace = true }` was the spelling that failed, and it failed
/// invisibly: `[workspace.dependencies]` carried a version on this crate until
/// ADR-0057 dropped it, so inheriting the entry inherited the coupling.
/// `crates/happenstance/Cargo.toml` spells the identical dependency
/// `{ path = "../happenstance-testkit" }` and explains why at length; this
/// crate joined the release set after that diagnosis was written and did not
/// inherit it.
///
/// The root entry is versionless now, and `xtask/src/package.rs`'s
/// `testkit_dev_dependencies_are_versionless` holds every publishable crate to
/// that — inherited or explicit — so inheriting is no longer the defect it was.
/// This check stays stricter than the gate on purpose: it is a check on *this*
/// manifest, it covers `happenstance-sync-testkit` too, which the gate does not
/// read, and a path-only line here does not depend on anyone keeping the root
/// entry the way it is.
fn publish_order_problems(manifest: &str, name: &str) -> Vec<String> {
    let lines = dependency_lines(manifest, name);

    let [(number, line)] = lines.as_slice() else {
        return vec![format!(
            "expected exactly one `{name}` dependency line in Cargo.toml, found {}",
            lines.len()
        )];
    };

    let mut problems = Vec::new();
    if line.contains("workspace") {
        problems.push(format!(
            "Cargo.toml:{number} inherits the {name} dependency from \
             `[workspace.dependencies]`, where this manifest cannot see whether a version \
             requirement has come back: {line:?}"
        ));
    }
    if line.contains("version") {
        problems.push(format!(
            "Cargo.toml:{number} states a version requirement on a dev-dependency: {line:?}"
        ));
    }
    if !line.contains("path") {
        problems.push(format!(
            "Cargo.toml:{number} does not reach {name} by path, so cargo cannot strip \
             it from the published manifest: {line:?}"
        ));
    }
    problems
}

/// Neither path-only dev-dependency constrains this crate's release order.
///
/// See [`publish_order_problems`] for the mechanism and for what it cannot see.
#[test]
fn path_only_dev_dependencies_carry_no_version_requirement() {
    for name in PATH_ONLY_DEV_DEPENDENCIES {
        let problems = publish_order_problems(MANIFEST, name);
        assert!(
            problems.is_empty(),
            "this crate cannot be published until {name} is, for a dependency no \
             consumer of it ever sees:\n- {}",
            problems.join("\n- ")
        );
    }
}

/// The check above rejects the three spellings that reintroduce the coupling,
/// and accepts the one the sibling crate already uses.
///
/// RS-81-5: a lint that is only ever run against a passing input is a lint whose
/// failure path has never executed. The first case is this manifest's own line
/// verbatim as it stood before the fix.
#[test]
fn the_publish_order_check_rejects_every_spelling_that_carries_a_version() {
    for wrong in [
        "[dev-dependencies]\nhappenstance-testkit = { workspace = true, features = [\"proptest\"] }\n",
        "[dev-dependencies]\nhappenstance-testkit.workspace = true\n",
        "[dev-dependencies]\nhappenstance-testkit = { version = \"0.2.0-alpha.1\", path = \"../happenstance-testkit\" }\n",
    ] {
        assert!(
            !publish_order_problems(wrong, "happenstance-testkit").is_empty(),
            "the coupling was spelled {wrong:?} and the check stayed green"
        );
    }

    let right = "[dev-dependencies]\n\
                 happenstance-testkit = { path = \"../happenstance-testkit\", features = [\"proptest\"] }\n";
    assert!(
        publish_order_problems(right, "happenstance-testkit").is_empty(),
        "the path-only spelling `crates/happenstance/Cargo.toml` already uses was rejected"
    );
}

/// The section header line `number` (1-based) of `manifest` sits under.
fn section_of(manifest: &str, number: usize) -> Option<&str> {
    manifest
        .lines()
        .take(number)
        .map(str::trim)
        .filter(|line| line.starts_with('['))
        .last()
}

/// What is wrong with how this manifest reaches `happenstance-sync`, if
/// anything.
///
/// One line, under `[dependencies]`, `optional = true` so a consumer who never
/// replicates compiles none of it (and none of `happenstance-core/serde`), and
/// `workspace = true` so it carries the root entry's version requirement, which
/// a published crate's normal dependency must. And the `sync` feature names it
/// with `dep:`, so no implicit feature of the same name appears.
fn sync_dependency_problems(manifest: &str) -> Vec<String> {
    let name = "happenstance-sync";
    let lines = dependency_lines(manifest, name);
    let [(number, line)] = lines.as_slice() else {
        return vec![format!(
            "expected exactly one `{name}` dependency line in Cargo.toml, found {}",
            lines.len()
        )];
    };

    let mut problems = Vec::new();
    if section_of(manifest, *number) != Some("[dependencies]") {
        problems.push(format!(
            "Cargo.toml:{number} is not under `[dependencies]`, so the feature cannot reach it: \
             {line:?}"
        ));
    }
    if !line.contains("optional = true") {
        problems.push(format!(
            "Cargo.toml:{number} is not optional, so every consumer compiles the port and \
             `happenstance-core/serde`: {line:?}"
        ));
    }
    if !line.contains("workspace = true") {
        problems.push(format!(
            "Cargo.toml:{number} does not inherit the root entry, so it carries no version \
             requirement and `cargo publish` refuses it: {line:?}"
        ));
    }
    let feature = manifest
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("sync = ["));
    if !feature.is_some_and(|line| line.contains("\"dep:happenstance-sync\"")) {
        problems.push(format!(
            "the `sync` feature does not name `dep:{name}`: {feature:?}"
        ));
    }
    problems
}

/// The port arrives through one optional, versioned, normal dependency that
/// only `sync` turns on (#108 part E).
#[test]
fn the_sync_dependency_is_optional_and_inherits_the_workspace_entry() {
    let problems = sync_dependency_problems(MANIFEST);
    assert!(problems.is_empty(), "- {}", problems.join("\n- "));
}

/// The check above rejects the spellings that are each a real defect: a
/// non-optional edge (every consumer pays for serde), the path-only spelling
/// this manifest used while the port was unpublished (publish refuses it), a
/// dev-dependency (the feature reaches nothing), and a feature without `dep:`.
#[test]
fn the_sync_dependency_check_rejects_each_wrong_spelling() {
    let feature = "[features]\nsync = [\"event-store\", \"dep:happenstance-sync\"]\n";
    for wrong in [
        format!("[dependencies]\nhappenstance-sync.workspace = true\n{feature}"),
        format!("[dependencies]\nhappenstance-sync = {{ path = \"../happenstance-sync\", optional = true }}\n{feature}"),
        format!("[dev-dependencies]\nhappenstance-sync = {{ workspace = true, optional = true }}\n{feature}"),
        "[dependencies]\nhappenstance-sync = { workspace = true, optional = true }\n[features]\nsync = [\"happenstance-sync\"]\n".to_owned(),
    ] {
        assert!(
            !sync_dependency_problems(&wrong).is_empty(),
            "accepted: {wrong:?}"
        );
    }
    let right = format!(
        "[dependencies]\nhappenstance-sync = {{ workspace = true, optional = true }}\n{feature}"
    );
    assert_eq!(sync_dependency_problems(&right), Vec::<String>::new());
}
