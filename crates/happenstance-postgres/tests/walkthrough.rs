//! `examples/walkthrough.rs`, run against a live server (#594).
//!
//! The example is the path an application on Postgres takes, so it has to run
//! somewhere and not only compile. This target runs the program itself, as a
//! reader would, against the fixture's server and a schema of its own.
//!
//! Gated as `remint.rs` is: it needs the server and is `#[ignore]`d with a
//! reason, and CI's live-postgres job runs it with `-- --ignored`.
//!
//! ```console
//! cargo test -p happenstance-postgres --all-features --test walkthrough -- --ignored
//! ```

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::process::Command;

use support::PostgresFixture;

/// Runs the example once and answers what it printed.
///
/// Through `cargo run`, because cargo names a binary's path to a test and not
/// an example's, and `--test walkthrough` alone does not build the example.
fn run_the_example(url: &str, schema: &str) -> String {
    let output = Command::new(env!("CARGO"))
        .args([
            "run",
            "--quiet",
            "--locked",
            "--package",
            "happenstance-postgres",
            "--all-features",
            "--example",
            "walkthrough",
        ])
        .env("DATABASE_URL", url)
        // The driver reads this as `psql` does. It puts the example's tables in
        // this test's schema without the example knowing about schemas.
        .env("PGOPTIONS", format!("-c search_path={schema}"))
        .output()
        .expect("cargo starts");
    assert!(
        output.status.success(),
        "the example failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("the example prints text")
}

/// Two runs into one schema. The second applies every migration again and
/// resumes from the first one's checkpoint, so a projection that replayed, or
/// one that missed an event, would print a different number.
#[tokio::test]
#[ignore = "needs a live Postgres; run with `-- --ignored` (starts a container, or set HAPPENSTANCE_POSTGRES_URL)"]
async fn the_walkthrough_runs_twice_and_its_read_model_agrees() {
    let fixture = PostgresFixture::new();
    // Building the pool is what creates the schema.
    drop(fixture.pool_for_test().await);
    let url = support::server_url().await;

    assert_eq!(
        run_the_example(url, fixture.schema()),
        "teapots on hand, from the read model: 2\n",
        "five received and three sold"
    );
    assert_eq!(
        run_the_example(url, fixture.schema()),
        "teapots on hand, from the read model: 4\n",
        "two more, on top of the two already there"
    );
}
