//! Source-reading assertions over the falsification drill under step 3.
//!
//! The drill tells a reader which failure they will see. No doctest checks
//! that, so these tests compare what the page quotes, byte for byte, with what
//! a recorded run produced. They catch a drill written from imagination.
//!
//! How the drill is worded or laid out is not checked here (#616).

use std::path::{Path, PathBuf};

/// The page the drill lives on.
const PAGE: &str = "docs/first-encounter.md";
/// The step the drill sits at the bottom of.
const STEP: &str = "## A condition that refuses";
/// The drill's heading, supplied by `tension-resolutions/_resolutions.md`
/// § Anchor table, which read the emitted fragment id off a render.
const DRILL: &str = "### Try it wrong, then put it back";
/// The tier-4 transcript. The only record initiative DoD-4 will ever have.
const OBSERVATION: &str = ".bklg/docs-that-teach/application-author-path/\
                          boundary-falsification-drill/_drill-observation.md";
/// The second, already-real mount: the same scenario as a `#[tokio::test]`.
const TWIN: &str = "crates/happenstance/tests/boundary_refusal.rs";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits one level below the repository root")
        .to_path_buf()
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(root().join(rel))
        .unwrap_or_else(|_| panic!("{rel} is readable"))
        .replace("\r\n", "\n")
}

/// Step 3's lines, from its heading to the end of the page.
fn step_three(page: &str) -> Vec<&str> {
    let lines: Vec<&str> = page.lines().collect();
    let at = lines
        .iter()
        .position(|line| line.trim_end() == STEP)
        .unwrap_or_else(|| panic!("`{STEP}` is not a heading on {PAGE}"));
    lines[at..]
        .iter()
        .enumerate()
        .take_while(|(offset, line)| *offset == 0 || !line.starts_with("## "))
        .map(|(_, line)| *line)
        .collect()
}

/// The drill's own lines, from its `###` to the end of the step.
fn drill(page: &str) -> Vec<String> {
    let step = step_three(page);
    let at = step
        .iter()
        .position(|line| line.trim_end() == DRILL)
        .unwrap_or_else(|| panic!("`{DRILL}` is not under `{STEP}` on {PAGE}"));
    step[at..].iter().map(|line| (*line).to_owned()).collect()
}

// ---------------------------------------------------------------------------
// AC-002 and AC-003 — executed at both mounts, and no fence is exempt
// ---------------------------------------------------------------------------

#[test]
fn the_twin_asserts_refusal_with_the_condition_and_acceptance_without() {
    let twin = read(TWIN);
    assert!(
        twin.contains("#[tokio::test]"),
        "{TWIN} is not an executed test"
    );
    assert!(
        twin.contains("Err(AppendError::ConditionViolated(_))"),
        "{TWIN} does not assert the refusal"
    );
    assert!(
        twin.contains("Some(&condition)") && twin.contains("None"),
        "{TWIN} does not run the scenario both with and without the condition, \
         so it cannot show the boundary is what does the work"
    );
    assert!(
        !twin.contains("#[ignore]") && !twin.contains("todo!"),
        "{TWIN} opts itself out"
    );
}

#[test]
fn no_fence_is_allowed_to_opt_out_of_the_compiler() {
    let lint = read("xtask/src/lint_narrative.rs");
    assert!(
        lint.contains("const IGNORE_ALLOWANCES: &[(&str, &str, &str)] = &[];"),
        "the allowance list gained an entry; this project ships zero opted-out \
         fences"
    );
}

// ---------------------------------------------------------------------------
// AC-005 and AC-006 — the transcript exists, and the page quotes it
// ---------------------------------------------------------------------------

#[test]
fn the_transcript_records_both_directions() {
    let record = read(OBSERVATION);
    for required in [
        "## The starting tree",
        "## Direction one — the boundary removed",
        "## Direction two — the boundary restored",
    ] {
        assert!(
            record.contains(required),
            "{OBSERVATION} is missing `{required}`; a transcript missing either \
             direction fails the criterion"
        );
    }
    assert!(
        record.contains("git status --porcelain"),
        "{OBSERVATION} does not record the closing clean-tree check"
    );
}

#[test]
fn the_pages_quoted_failure_is_byte_equal_to_the_recorded_one() {
    let page = read(PAGE);
    let record = read(OBSERVATION);
    let body = drill(&page);

    // Every line inside the drill's quoted blocks must appear, byte for byte,
    // in the transcript. This is the check that catches a failure written from
    // imagination and reconciled afterwards.
    let mut fenced = false;
    let mut quoted = 0;
    for line in &body {
        if line.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if !fenced || line.trim().is_empty() {
            continue;
        }
        quoted += 1;
        assert!(
            record.contains(line.trim_end()),
            "the drill quotes a line the recorded run never produced: {line}"
        );
    }
    assert!(quoted > 0, "the drill quotes no output at all");
}

#[test]
fn the_quoted_failure_is_copy_faithful() {
    let page = read(PAGE);
    let body = drill(&page);
    let mut fenced = false;
    for line in &body {
        if line.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if !fenced {
            continue;
        }
        assert!(
            !line.contains('…') && !line.contains("..."),
            "the quoted output is elided: {line}"
        );
        assert!(
            !line.starts_with("$ ") || !line.contains("&&"),
            "a chained shell line is not what the reader runs: {line}"
        );
    }
}
