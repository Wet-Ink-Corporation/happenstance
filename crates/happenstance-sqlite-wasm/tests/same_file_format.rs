//! The file is `happenstance-sqlite`'s, and stays so.
//!
//! This crate says that one opens a file it wrote. No adapter depends on another,
//! so the two texts are compared instead of one being used.

#![cfg(not(target_arch = "wasm32"))]

/// This crate's scripts.
const HERE: &str = include_str!("../src/schema.rs");

/// The files that hold that crate's.
const THERE: [&str; 3] = [
    include_str!("../../happenstance-sqlite/src/event_store.rs"),
    include_str!("../../happenstance-sqlite/src/event_store/write_group.rs"),
    include_str!("../../happenstance-sqlite/src/event_store/removal.rs"),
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
    let here = scripts(HERE);
    let there: Vec<String> = THERE.iter().flat_map(|source| scripts(source)).collect();

    assert_eq!(here.len(), 3, "a file at version 3 has had three scripts");
    assert_eq!(here, there, "the two crates run different scripts");
}

/// Rejects a migration added to one crate alone, wherever it was written. Each
/// would then refuse the other's files.
#[test]
fn both_crates_write_the_same_version() {
    // A checkout on Windows may end its lines with a carriage return.
    let says = |source: &str, line: &str| source.replace('\r', "").contains(line);

    assert!(says(HERE, "\npub(crate) const VERSION: u32 = 3;\n"));
    assert!(
        THERE
            .iter()
            .any(|source| says(source, "\npub const SCHEMA_VERSION: u32 = 3;\n"))
    );
}
