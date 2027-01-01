//! The rendered command-loop surface, read off the crate's own source.
//!
//! These hold the facts a doc comment can get wrong while it still compiles:
//! the retry policy, the attributes and the feature badges. No compiler runs
//! here, and none of them checks how a page is phrased or ordered.

use std::path::{Path, PathBuf};

fn src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

/// One line ending, whatever the checkout used.
///
/// Every window below is cut with `\n`: `\n\n` for the attribute block that
/// belongs to *one* item, `\n}\n` for the end of an enum. This repository is
/// cloned with `core.autocrlf=true`, so on Windows those separators are `\r\n`
/// and neither cut lands. The loud half is a panic — `the enum is terminated`.
/// The quiet half is worse: `rsplit("\n\n")` finds no separator, yields the
/// **whole file above the item**, and every `contains` riding on it then passes
/// on an attribute written anywhere else in the module. Normalising here is
/// what keeps the windows narrow, on every platform.
fn normalise(source: &str) -> String {
    source.replace("\r\n", "\n")
}

fn read(name: &str) -> String {
    normalise(
        &std::fs::read_to_string(src().join(name)).expect("the crate's own source is readable"),
    )
}

/// The `///` block immediately above the line containing `declaration`.
fn doc_block_above(source: &str, declaration: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let at = lines
        .iter()
        .position(|line| line.trim_start().starts_with(declaration))
        .unwrap_or_else(|| panic!("`{declaration}` is not declared in that file"));

    let mut block = Vec::new();
    for line in lines[..at].iter().rev() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("///") {
            block.push(rest.strip_prefix(' ').unwrap_or(rest).to_owned());
            continue;
        }
        if trimmed.starts_with("#[") || trimmed.starts_with("//") {
            continue;
        }
        break;
    }
    block.reverse();
    block.join("\n")
}

// ---------------------------------------------------------------------------
// AC-009 — the crate root's links resolve
// ---------------------------------------------------------------------------

/// The two links on the crate root that depend on features resolve in every
/// build.
///
/// They are reference links, `[text][name]`, because a plain `](commit)` is a
/// hard rustdoc error in a build without `json`. Rustdoc does not report a
/// reference with no definition: it prints the brackets. So each name needs
/// one definition for the build that has the item and one for the build that
/// does not.
#[test]
fn feature_dependent_links_are_defined_in_every_build() {
    let root = read("lib.rs");
    for definition in [
        r#"cfg_attr(feature = "json", doc = "[command-loop]: commit")"#,
        r#"cfg_attr(not(feature = "json"), doc = "[command-loop]: commit_with")"#,
        "    all(feature = \"memory\", feature = \"json\"),\n    \
         doc = \"[testing-module]: testing\"",
        "    not(all(feature = \"memory\", feature = \"json\")),\n    \
         doc = \"[testing-module]: https://docs.rs/happenstance/",
    ] {
        assert!(
            root.contains(definition),
            "lib.rs no longer defines this link for one of its builds: {definition}"
        );
    }
}

/// Nothing here takes a name the contract crate already publishes.
///
/// The opening assertion was `contains("pub use happenstance_core::*;")` — the
/// fourth green check in this crate to require the glob by name, and the fourth
/// reason the leak read as policy. Whether the contract's surface arrives, and
/// under which gate, is `tests/contract_surface.rs`'s subject now.
#[test]
fn no_item_shadows_a_core_name() {
    for shadowed in ["Query", "EventStore", "Tags", "Event", "AppendError"] {
        for declaration in [
            "pub trait ",
            "pub enum ",
            "pub struct ",
            "pub fn ",
            "pub async fn ",
        ] {
            let banned = format!("{declaration}{shadowed}");
            let source = read("command.rs");
            assert!(
                !source.contains(&banned),
                "command.rs declares `{banned}`, which shadows a contract name"
            );
        }
    }
}

#[test]
fn retry_policy_is_on_commit_itself() {
    let source = read("command.rs");
    let block = doc_block_above(&source, "pub async fn commit<");

    for required in ["re-read", "verbatim", "lost update", "# Errors"] {
        assert!(
            block.contains(required),
            "`commit`'s own page does not state `{required}`"
        );
    }
    // RS-70-5: the alternative that lost, named once, where the reader is.
    assert!(
        block.contains("The alternative that lost"),
        "`commit` does not name the alternative that lost"
    );
    for deferral in ["see the specification", "see `spec/", "see SPECIFICATION"] {
        assert!(
            !block.contains(deferral),
            "`commit` defers its policy to another document: `{deferral}`"
        );
    }
}

// ---------------------------------------------------------------------------
// AC-003, AC-007 — the value and the vocabulary, read off the source
// ---------------------------------------------------------------------------

#[test]
fn committed_is_non_exhaustive_and_must_use() {
    let source = read("command.rs");
    let at = source
        .find("pub struct Committed")
        .expect("`Committed` is declared");
    let attributes = &source[..at];

    assert!(
        attributes.ends_with("#[non_exhaustive]\n")
            || attributes.contains("#[non_exhaustive]\npub struct Committed")
            || attributes
                .rsplit("\n\n")
                .next()
                .is_some_and(|near| near.contains("#[non_exhaustive]")),
        "`Committed` is not `#[non_exhaustive]`, so a later field is a breaking change"
    );
    assert!(
        attributes
            .rsplit("\n\n")
            .next()
            .is_some_and(|near| near.contains("#[must_use")),
        "`Committed` is not `#[must_use]`, so a dropped outcome compiles quietly"
    );
}

#[test]
fn no_string_payloads_in_command_error() {
    let source = read("command.rs");
    let at = source
        .find("pub enum CommandError")
        .expect("`CommandError` is declared");
    let body = source[at..]
        .split_once("\n}\n")
        .map(|(body, _)| body)
        .expect("the enum is terminated");

    for banned in [": String", "(String)", ": Box<str>", "(Box<str>)"] {
        assert!(
            !body.contains(banned),
            "`CommandError` carries a `{banned}` payload; a string loses the chain"
        );
    }
    assert!(
        body.contains("#[non_exhaustive]") || source[..at].contains("#[non_exhaustive]"),
        "`CommandError` is not `#[non_exhaustive]`"
    );
    // Every carried error is a typed source a caller can walk to.
    assert!(
        body.matches("#[source]").count() >= 5,
        "not every `CommandError` payload is a typed `#[source]`"
    );
}

#[test]
fn retry_has_no_default() {
    let source = read("command.rs");
    assert!(
        !source.contains("impl Default for Retry"),
        "`Retry` has a `Default`, so the bound is a hidden 3 again"
    );
    let at = source
        .find("pub struct Retry")
        .expect("`Retry` is declared");
    let attributes = source[..at]
        .rsplit("\n\n")
        .next()
        .unwrap_or_default()
        .to_owned();
    assert!(
        !attributes.contains("Default"),
        "`Retry` derives `Default`: {attributes}"
    );
}

// ---------------------------------------------------------------------------
// AC-010 — the gate a reader can see
// ---------------------------------------------------------------------------

#[test]
fn docsrs_metadata_is_present() {
    let manifest = normalise(
        &std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
            .expect("the crate's own manifest is readable"),
    );
    assert!(manifest.contains("[package.metadata.docs.rs]"));
    assert!(manifest.contains("all-features = true"));
    assert!(manifest.contains(r#"rustdoc-args = ["--cfg", "docsrs"]"#));
    assert!(read("lib.rs").contains("#![cfg_attr(docsrs, feature(doc_cfg))]"));

    // `commit` is the JSON convenience, so its page must say which feature
    // turns it on. `commit_with` is ungated and must not be gated.
    let source = read("command.rs");
    let at = source
        .find("pub async fn commit<")
        .expect("`commit` is declared");
    let attributes = source[..at]
        .rsplit("\n\n")
        .next()
        .unwrap_or_default()
        .to_owned();
    assert!(
        attributes.contains("#[cfg(feature = \"json\")]"),
        "`commit` is not gated on `json`"
    );
    assert!(
        attributes.contains("#[cfg_attr(docsrs, doc(cfg(feature = \"json\")))]"),
        "`commit` renders no gate badge"
    );

    let with = source
        .find("pub async fn commit_with<")
        .expect("`commit_with` is declared");
    let with_attributes = source[..with]
        .rsplit("\n\n")
        .next()
        .unwrap_or_default()
        .to_owned();
    assert!(
        !with_attributes.contains("#[cfg(feature"),
        "`commit_with` is feature-gated; it is the ungated door"
    );
}
