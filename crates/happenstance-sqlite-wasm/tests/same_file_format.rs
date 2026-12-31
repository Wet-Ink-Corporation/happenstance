//! The file is `happenstance-sqlite`'s, and stays so.
//!
//! This crate says that one opens a file it wrote. No adapter depends on another,
//! so the two texts are compared instead of one being used.

#![cfg(not(target_arch = "wasm32"))]

/// This crate's scripts: three for the log, two for the read models, and the
/// table the conformance suite writes to.
const HERE: [&str; 3] = [
    include_str!("../src/schema.rs"),
    include_str!("../src/projection_store/schema.rs"),
    include_str!("../src/projection_store/probe.rs"),
];

/// The files that hold that crate's.
const THERE: [&str; 5] = [
    include_str!("../../happenstance-sqlite/src/event_store.rs"),
    include_str!("../../happenstance-sqlite/src/event_store/write_group.rs"),
    include_str!("../../happenstance-sqlite/src/event_store/removal.rs"),
    include_str!("../../happenstance-sqlite/src/projection_store.rs"),
    include_str!("../../happenstance-sqlite/src/projection_store/protection.rs"),
];

/// The SQL each `const NAME: &str = "\` in a source holds, in order.
#[cfg(test)]
fn scripts(source: &str) -> Vec<String> {
    source
        .replace('\r', "")
        .split(": &str = \"\\\n")
        .skip(1)
        .filter_map(|rest| rest.split_once("\";"))
        .map(|(script, _)| script.to_owned())
        .collect()
}

/// Rejects a change to either crate's tables that leaves the other behind.
#[test]
fn both_crates_create_the_same_tables() {
    // Sorted, because the two crates do not divide them among files alike.
    let all = |sources: &[&str]| -> Vec<String> {
        let mut all: Vec<String> = sources.iter().flat_map(|source| scripts(source)).collect();
        all.sort();
        all
    };
    let here = all(&HERE);

    assert_eq!(here.len(), 6, "a script is missing from the comparison");
    assert_eq!(here, all(&THERE), "the two crates run different scripts");
}

/// Rejects a migration added to one crate alone, wherever it was written. Each
/// would then refuse the other's files.
#[test]
fn both_crates_write_the_same_versions() {
    let [log, .., read_models, _] = THERE;
    for (source, line) in [
        (HERE[0], "\npub(crate) const VERSION: u32 = 3;\n"),
        (log, "\npub const SCHEMA_VERSION: u32 = 3;\n"),
        (HERE[1], "\nconst VERSION: u32 = 2;\n"),
        (read_models, "\npub const SCHEMA_VERSION: u32 = 2;\n"),
        (HERE[1], "\nconst BASELINE: u32 = 1;\n"),
        (read_models, "\nconst BASELINE_SCHEMA_VERSION: u32 = 1;\n"),
    ] {
        assert!(source.replace('\r', "").contains(line), "no {line:?}");
    }
}
