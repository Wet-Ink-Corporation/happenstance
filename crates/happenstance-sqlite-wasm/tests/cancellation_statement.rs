//! ES-23 has every adapter say what dropping an `append` future does.
//!
//! The answer is in the event store module's `# Cancellation` section, and it
//! rests on `append` having no `.await`. The first test fails if the section
//! goes, the second if the fact under it does.

#![cfg(not(target_arch = "wasm32"))]

const EVENT_STORE: &str = include_str!("../src/event_store.rs");
const INGEST: &str = include_str!("../src/event_store/ingest.rs");
const CRATE_ROOT: &str = include_str!("../src/lib.rs");

/// The source without its comments.
#[cfg(test)]
fn code(source: &str) -> String {
    source
        .lines()
        .map(|line| line.split("//").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The body of `append`, up to the method after it.
#[cfg(test)]
fn append_body(code: &str) -> Option<&str> {
    let (_, after) = code.split_once("async fn append(")?;
    let (body, _) = after.split_once("async fn head(")?;
    Some(body)
}

#[test]
fn the_crate_says_what_a_dropped_append_does() {
    let (_, after) = EVENT_STORE
        .split_once("//! # Cancellation")
        .expect("the event store module has the section");
    let section: Vec<&str> = after
        .split("//! # ")
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .filter(|word| *word != "//!")
        .collect();
    let section = section.join(" ");

    for words in ["ES-23", "cannot be cancelled", "MUST NOT"] {
        assert!(section.contains(words), "{words:?} is not in: {section}");
    }
    assert!(
        CRATE_ROOT.contains("`# Cancellation` section"),
        "the crate's front page no longer points at it"
    );
}

#[test]
fn append_waits_for_nothing() {
    let code = code(EVENT_STORE);
    let body = append_body(&code).expect("append is followed by head");

    assert!(body.contains("append(connection"), "this is not the body");
    assert!(!body.contains(".await"), "append can now be cancelled");
}

/// An ingest writes inside one poll for the same reason an append does.
#[test]
fn ingest_waits_for_nothing() {
    let code = code(INGEST);
    let body = code
        .split_once("async fn ingest(")
        .and_then(|(_, after)| after.split_once("async fn watermark("))
        .map(|(body, _)| body)
        .expect("ingest is followed by watermark");

    assert!(body.contains("ingest(connection"), "this is not the body");
    assert!(!body.contains(".await"), "an ingest can now be cancelled");
}

/// Rejects a search that would miss an `.await` where there is one.
#[test]
fn the_search_finds_an_await() {
    let with_one = code("async fn append() {\n    // .await\n    work().await;\n}\nasync fn head(");

    assert!(append_body(&with_one).is_some_and(|body| body.contains(".await")));
}
