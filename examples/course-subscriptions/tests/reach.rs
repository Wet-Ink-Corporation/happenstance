//! Reach assertions over the worked-example handoff.
//!
//! No compiler runs here, and that is deliberate. The extraction that makes
//! this example's explanation *surfaced* rather than paraphrased is an
//! `include_str!` line and a file; the page that makes it *reachable* is prose
//! and two links. Every one of those can be deleted or quietly re-pointed while
//! the workspace still builds, every doctest still passes and `cargo doc` still
//! exits 0. These assertions are the ones that go red.
//!
//! How the page is worded is not checked here (#616).
//!
//! They live in the example's own crate rather than in a sixth `xtask` lint
//! because `cargo test --locked --workspace --all-features` already sweeps a
//! `publish = false` crate, so the check costs no new gate step and no new
//! target — and because the artefact most of it guards is this crate's own
//! module documentation.
//!
//! Reading a sibling artefact as text is this repository's own precedent for
//! the class: `cargo xtask lints` is five such checks, and
//! `examples/course-subscriptions/tests/runs.rs` already reads `main.rs` for
//! the claims a run cannot observe.

use std::path::{Path, PathBuf};

/// The single copy of the example's own explanation.
const OVERVIEW: &str = "examples/course-subscriptions/src/overview.md";
/// The example's source, and the second render path for `OVERVIEW`'s bytes.
const MAIN: &str = "examples/course-subscriptions/src/main.rs";
/// The handoff page.
const PAGE: &str = "docs/read-the-worked-example.md";
/// The slice-mate's bridge page, which carries the one link into `PAGE`.
const BRIDGE: &str = "docs/carry-your-invariant.md";
/// HS-P0020's harness — the `include_str!` line that makes `PAGE` a page.
const HARNESS: &str = "xtask/src/narrative.rs";

/// The doctest module `PAGE` must be registered under.
const MODULE: &str = "mod read_the_worked_example {";
/// The include the harness must carry, spelled as the checker spells it.
const INCLUDE: &str = "include_str!(\"../../docs/read-the-worked-example.md\")";

/// The DT-1 anchor's heading text, on the page that owns it.
const ANCHOR_HEADING: &str = "## Where your streams went";

/// Link text that tells a screen-reader user nothing out of a link list.
const EMPTY_LINK_TEXT: [&str; 4] = ["here", "this", "link", "click here"];

/// The repository root, from this crate's manifest directory.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the example sits two levels below the repository root")
        .to_path_buf()
}

/// Read a repo-relative file with its line endings normalised to `\n`.
///
/// This repository is developed on Windows with `core.autocrlf = true`, so a
/// freshly checked-out file is CRLF and every `find` below would answer a
/// different question on a clean clone than in an editor's buffer.
fn read(rel: &str) -> String {
    std::fs::read_to_string(root().join(rel))
        .unwrap_or_else(|_| panic!("{rel} is readable"))
        .replace("\r\n", "\n")
}

/// Every `](target)` on a page, in source order, with the link's text.
fn links(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let flat = text.replace('\n', " ");
    let mut rest = flat.as_str();
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let Some(close) = after.find("](") else {
            break;
        };
        let target = &after[close + 2..];
        let Some(end) = target.find(')') else {
            break;
        };
        out.push((
            after[..close].trim().to_owned(),
            target[..end].trim().to_owned(),
        ));
        rest = &target[end + 1..];
    }
    out
}

/// AC-001 — the explanation moved, and there is exactly one copy of it.
#[test]
fn overview_is_the_only_copy() {
    let overview = read(OVERVIEW);
    assert!(
        overview.trim().len() > 400,
        "{OVERVIEW} is empty or a stub; the extraction moves the whole module doc"
    );

    let main = read(MAIN);
    assert!(
        main.contains("#![doc = include_str!(\"overview.md\")]"),
        "{MAIN} does not include {OVERVIEW}; verbatim is a property of the build, \
         and without this line it is a property of nobody"
    );
    assert!(
        !main
            .lines()
            .any(|line| line.trim_start().starts_with("//!")),
        "{MAIN} still carries a `//!` module-doc line; the move left a second copy behind"
    );

    let opening = overview
        .lines()
        .find(|line| !line.trim().is_empty())
        .expect("the explanation has an opening line");
    assert!(
        !read(PAGE).contains(opening),
        "{PAGE} pastes the explanation's opening line; two copies is the defect, \
         not a tolerance"
    );
}

/// AC-002 — the page is registered, one module for one included file.
#[test]
fn page_is_registered() {
    let harness = read(HARNESS);
    assert!(
        harness.contains(MODULE),
        "{HARNESS} declares no `{MODULE}`; a page the harness does not name is \
         the checker's `unregistered` state, not a page"
    );
    assert!(
        harness.contains(INCLUDE),
        "{HARNESS} does not include {PAGE}; its content is never compiled"
    );

    let start = harness.find(MODULE).expect("the module was found above");
    let block = &harness[start..];
    let end = block.find("\n}").expect("the module block is closed");
    assert_eq!(
        block[..end].matches("include_str!").count(),
        1,
        "the `read_the_worked_example` module carries more than one `include_str!`; \
         concatenated includes report a failure at a line counted from the first file"
    );
}

/// AC-006 — the chain from the bridge to the example holds, in both links.
#[test]
fn the_chain_holds() {
    let bridge = read(BRIDGE);
    assert!(
        bridge.contains("read-the-worked-example.md"),
        "{BRIDGE} carries no link to {PAGE}; the good example is unreachable from \
         the page whose reader is looking for it"
    );
    assert!(
        bridge.contains(ANCHOR_HEADING),
        "{BRIDGE} no longer carries `{ANCHOR_HEADING}`, so {PAGE}'s DT-1 citation \
         points at a heading that is not there"
    );

    let page = read(PAGE);
    let found = links(&page);
    let targets: Vec<&str> = found.iter().map(|(_, target)| target.as_str()).collect();
    let overview_at = targets
        .iter()
        .position(|target| target.ends_with("overview.md"))
        .unwrap_or_else(|| panic!("{PAGE} does not link {OVERVIEW}"));
    let source_at = targets
        .iter()
        .position(|target| target.ends_with("main.rs"))
        .unwrap_or_else(|| panic!("{PAGE} does not link {MAIN}"));
    assert!(
        overview_at < source_at,
        "the source link comes before the explanation link; the reader leaves to \
         one file, then to the source"
    );
    assert_eq!(
        source_at,
        targets.len() - 1,
        "the link to {MAIN} is not last on the page"
    );

    for (text, target) in &found {
        assert!(
            !EMPTY_LINK_TEXT.contains(&text.to_lowercase().trim_matches('*')),
            "the link text {text:?} says nothing standing alone in a link list"
        );
        let path = target.split('#').next().unwrap_or(target);
        if path.is_empty() {
            continue;
        }
        assert!(
            root().join("docs").join(path).exists(),
            "the link {target:?} on {PAGE} resolves to no file on disk"
        );
    }
}
