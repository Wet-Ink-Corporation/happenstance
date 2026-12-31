//! The file is `happenstance-sqlite`'s, and stays so.
//!
//! This crate says a log from a browser opens in that one. No adapter depends
//! on another, so the two texts are compared instead of one being used.

#![cfg(not(target_arch = "wasm32"))]

/// This crate's scripts: three for the log, and two for the read models.
const HERE: [&str; 2] = [
    include_str!("../src/schema.rs"),
    include_str!("../src/projection_store/schema.rs"),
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
    let here: Vec<String> = HERE.iter().flat_map(|source| scripts(source)).collect();
    let there: Vec<String> = THERE.iter().flat_map(|source| scripts(source)).collect();

    assert_eq!(here.len(), 5, "a script is missing from the comparison");
    for script in here {
        assert!(
            there.contains(&script),
            "happenstance-sqlite does not run this:\n{script}"
        );
    }
}
