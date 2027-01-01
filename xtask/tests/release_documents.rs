//! What a release tag publishes, and what an adapter's front page says it passed.
//!
//! After 1.0.0 the crates version separately, and a tag names one of them
//! (ADR-0119). The release workflow's logic is in three scripts so that it can be
//! run here: a mistake in it is otherwise first seen with half a release on
//! crates.io, where nothing can be replaced.
//!
//! The scripts run on the workflow's Ubuntu runner and nowhere else, so the tests
//! that run them are for Linux.

use std::fs;
use std::path::{Path, PathBuf};

use toml::Table;

/// The repository's root.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The `version` of the crate at `crates/<name>`, or the workspace's where it
/// inherits one.
fn version_of(name: &str) -> Option<String> {
    let read = |path: PathBuf| -> Table {
        fs::read_to_string(path)
            .expect("the manifest is readable")
            .parse()
            .expect("the manifest is TOML")
    };
    let manifest = read(root().join("crates").join(name).join("Cargo.toml"));
    if let Some(own) = manifest.get("package")?.get("version")?.as_str() {
        return Some(own.to_owned());
    }
    let workspace = read(root().join("Cargo.toml"));
    let shared = workspace.get("workspace")?.get("package")?.get("version")?;
    Some(shared.as_str()?.to_owned())
}

/// Whether `readme` says that it passes `testkit` at `version`, and at no other.
///
/// Line breaks are the author's, so the page is read as one run of words.
fn states(readme: &str, testkit: &str, version: &str) -> bool {
    let words = readme.split_whitespace().collect::<Vec<_>>().join(" ");
    let link = format!("[`{testkit}`](https://crates.io/crates/{testkit}) {version}");
    words
        .split_once("**This release passes ")
        .and_then(|(_, after)| after.split_once("**"))
        .is_some_and(|(statement, _)| {
            statement
                .split(" and ")
                .any(|testkit_at_version| testkit_at_version == link)
        })
}

#[test]
fn every_adapter_states_the_testkits_it_passes() {
    for adapter in ["sqlite", "postgres", "neon", "cloudflare"] {
        let page = format!("crates/happenstance-{adapter}/README.md");
        let readme = fs::read_to_string(root().join(&page)).expect("the adapter has a README");
        for testkit in ["happenstance-testkit", "happenstance-sync-testkit"] {
            let version = version_of(testkit).expect("the testkit has a version");
            assert!(
                states(&readme, testkit, &version),
                "{page} does not say that it passes {testkit} {version}, which is the version \
                 its tests run against"
            );
        }
    }
}

#[test]
fn a_page_left_at_an_older_testkit_is_refused() {
    let page = "**This release passes\n[`kit`](https://crates.io/crates/kit)\n1.2.0**, and more.";
    assert!(states(page, "kit", "1.2.0"));
    assert!(!states(page, "kit", "1.2"));
    assert!(!states(page, "kit", "1.3.0"));
    assert!(!states("It passes kit 1.2.0.", "kit", "1.2.0"));
}

#[cfg(target_os = "linux")]
mod scripts {
    use std::process::{Command, Output};

    use super::{fs, root};

    /// Runs `scripts/<name>` with `args` from the repository's root.
    fn run(name: &str, args: &[&str], env: &[(&str, &str)]) -> Output {
        Command::new(root().join("scripts").join(name))
            .args(args)
            .envs(env.iter().copied())
            .current_dir(root())
            .output()
            .expect("the script starts")
    }

    /// Writes `text` to a file of this test's own and returns its path.
    fn file(name: &str, text: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        fs::write(&path, text).expect("the test's directory is writable");
        path.to_str().expect("the path is UTF-8").to_owned()
    }

    fn stdout(output: &Output) -> String {
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    const METADATA: &str = r#"{"packages":[
        {"name":"happenstance-core","version":"1.3.0"},
        {"name":"happenstance-neon","version":"1.2.0"}]}"#;

    #[test]
    fn a_crate_tag_is_checked_against_that_crate_alone() {
        let metadata = file("crate-tag.json", METADATA);
        let check = |tag| {
            run(
                "check-release-tag.sh",
                &[tag, "happenstance-core", "happenstance-neon"],
                &[("METADATA", &metadata)],
            )
            .status
            .success()
        };
        assert!(check("happenstance-neon-v1.2.0"));
        assert!(!check("happenstance-neon-v1.3.0"), "another crate's number");
        assert!(!check("happenstance-postgres-v1.2.0"), "a crate not listed");
        assert!(!check("v1.2.0"), "a shared number that one crate is not at");
        assert!(!check("neon-v1.2.0"), "a tag of neither shape");
    }

    #[test]
    fn a_shared_tag_is_checked_against_every_crate() {
        let metadata = file("shared-tag.json", &METADATA.replace("1.3.0", "1.2.0"));
        let output = run(
            "check-release-tag.sh",
            &["v1.2.0", "happenstance-core", "happenstance-neon"],
            &[("METADATA", &metadata)],
        );
        assert!(output.status.success(), "{output:?}");
        assert!(stdout(&output).contains("happenstance-core happenstance-neon"));
    }

    const CHANGELOG: &str = "# Changelog\n\n## [happenstance-neon 1.2.0] — 2027-03-01\n\nNeon.\n\n\
                             ## [1.2.0] — 2027-02-01\n\nEverything.\n";

    #[test]
    fn the_notes_for_a_crate_tag_are_that_crates_section() {
        let changelog = file("notes.md", CHANGELOG);
        let neon = run(
            "release-notes.sh",
            &["happenstance-neon-v1.2.0", &changelog],
            &[],
        );
        let notes = stdout(&neon);
        assert!(notes.starts_with("Neon.\n"), "{neon:?}");
        assert!(notes.contains("one crate, `happenstance-neon`"), "{notes}");

        let shared = stdout(&run("release-notes.sh", &["v1.2.0", &changelog], &[]));
        assert!(shared.starts_with("Everything.\n"), "{shared}");
        assert!(shared.contains("Every crate in this release"), "{shared}");

        let missing = run(
            "release-notes.sh",
            &["happenstance-core-v1.2.0", &changelog],
            &[],
        );
        assert!(!missing.status.success() && missing.stdout.is_empty());
    }

    /// The publish command with `echo` where `cargo` would be, against an index
    /// that has never heard of either crate.
    fn publish(version: &str, index: &str) -> Output {
        run(
            "publish-remaining.sh",
            &[
                version,
                "echo",
                "publish",
                "-p",
                "happenstance-core",
                "-p",
                "happenstance-neon",
            ],
            &[("INDEX", index)],
        )
    }

    #[test]
    fn a_crate_tag_publishes_that_crate_and_no_other() {
        // Both crates are on the registry, at the version before the tag's.
        let index = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("index");
        let directory = index.join("ha").join("pp");
        fs::create_dir_all(&directory).expect("the test's directory is writable");
        for name in ["happenstance-core", "happenstance-neon"] {
            fs::write(directory.join(name), "{\"vers\":\"1.1.0\"}\n")
                .expect("the entry is written");
        }
        let server = IndexServer::start(&index);

        let one = publish("happenstance-neon-v1.2.0", &server.url);
        assert_eq!(stdout(&one), "publish -p happenstance-neon\n", "{one:?}");

        let all = publish("1.2.0", &server.url);
        assert_eq!(
            stdout(&all),
            "publish -p happenstance-core -p happenstance-neon\n",
            "{all:?}"
        );

        let done = publish("happenstance-neon-v1.1.0", &server.url);
        assert!(done.status.success() && done.stdout.is_empty(), "{done:?}");

        let unknown = publish("happenstance-sqlite-v1.2.0", &server.url);
        assert!(!unknown.status.success() && unknown.stdout.is_empty());
    }

    /// A registry index on a local port, for as long as it is held.
    struct IndexServer {
        url: String,
        child: std::process::Child,
    }

    impl IndexServer {
        fn start(directory: &std::path::Path) -> Self {
            use std::io::BufRead;

            let mut child = Command::new("python3")
                .args(["-u", "-m", "http.server", "--bind", "127.0.0.1", "0"])
                .current_dir(directory)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("python3 is on the runner");
            let mut said = String::new();
            let pipe = child.stdout.as_mut().expect("the output is piped");
            std::io::BufReader::new(pipe)
                .read_line(&mut said)
                .expect("the server says where it listens");
            let port = said
                .split_whitespace()
                .nth(5)
                .expect("`Serving HTTP on ADDRESS port PORT`");
            Self {
                url: format!("http://127.0.0.1:{port}"),
                child,
            }
        }
    }

    impl Drop for IndexServer {
        fn drop(&mut self) {
            if let Err(problem) = self.child.kill().and_then(|()| self.child.wait()) {
                eprintln!("the index server was not stopped: {problem}");
            }
        }
    }
}
