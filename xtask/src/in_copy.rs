//! `cargo xtask in-copy <args>`: run a cargo command that rewrites manifests in a
//! copy of the workspace.
//!
//! `cargo hack --no-dev-deps` edits every `Cargo.toml` and puts it back when it
//! finishes. Stopped halfway, it never does: the tree is left without its
//! dev-dependencies, and the next commit can take that with it (#620). Here it
//! edits the copy, so stopping it leaves nothing to put back.
//!
//! The copy is `target/xtask/workspace`, which git ignores, and it holds the
//! files git would show: tracked, or new and not ignored, as they are in the
//! working tree now. It is brought up to date before each run and kept between
//! runs. A file that already matches is not written again, because cargo
//! rebuilds whatever has a new modification time.
//!
//! The build directory is the workspace's own, so the dependencies compiled for
//! the other steps are used here too. The workspace's crates are compiled again,
//! because cargo names a path crate's artifacts after its path.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::lint_kb::git;
use crate::spec_trace::workspace_root;

/// Where the copy lives, under the workspace root.
const COPY: &str = "target/xtask/workspace";

/// Repository-relative prefixes no crate in the workspace compiles.
///
/// The first is a correctness matter. The copy sits inside the workspace, so
/// cargo already reads the workspace's `.cargo/config.toml` on its way up from
/// there; a second one would *append* its `rustflags`, and different flags
/// recompile every dependency. The rest are records, and 60% of the files.
const LEFT_OUT: [&str; 7] = [
    ".cargo/",
    ".bklg/",
    ".redkiln/",
    ".temper/",
    "benchmarks/",
    "experiments/",
    "references/",
];

/// Brings the copy up to date and runs `cargo <args>` in it.
///
/// # Errors
///
/// When the copy cannot be brought up to date, or when cargo cannot be launched
/// or fails.
pub(crate) fn run(args: impl IntoIterator<Item = OsString>) -> Result<()> {
    let root = workspace_root()?;
    let copy = root.join(COPY);
    let listed = git(
        &root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    mirror(&root, &copy, &wanted(&listed))?;

    // A `CARGO_TARGET_DIR` that is set is inherited, and is already the
    // workspace's; unset, it would default to a directory inside the copy.
    let target =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from);
    let status = Command::new("cargo")
        .current_dir(&copy)
        .args(args)
        // Joined, because a relative one would now be read against the copy.
        .env("CARGO_TARGET_DIR", root.join(target))
        .status()
        .context("failed to launch `cargo`")?;
    if !status.success() {
        bail!("cargo failed in {COPY} with {status}");
    }
    Ok(())
}

/// The paths to copy, out of `git ls-files -z`.
fn wanted(listed: &str) -> BTreeSet<PathBuf> {
    listed
        .split('\0')
        .filter(|path| !path.is_empty() && !LEFT_OUT.iter().any(|out| path.starts_with(out)))
        .map(PathBuf::from)
        .collect()
}

/// Makes `copy` hold exactly `wanted` out of `root`, rewriting only what differs.
fn mirror(root: &Path, copy: &Path, wanted: &BTreeSet<PathBuf>) -> Result<()> {
    fs::create_dir_all(copy).with_context(|| format!("creating {}", copy.display()))?;
    remove_unwanted(copy, copy, wanted)?;
    for path in wanted {
        let (from, to) = (root.join(path), copy.join(path));
        let current = match fs::read(&from) {
            Ok(current) => current,
            // Tracked, and deleted in the working tree.
            Err(error) if error.kind() == io::ErrorKind::NotFound => match fs::remove_file(&to) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    return Err(error).with_context(|| format!("removing {}", to.display()));
                }
                _ => continue,
            },
            Err(error) => {
                return Err(error).with_context(|| format!("reading {}", from.display()));
            }
        };
        // An unreadable copy is one more reason to write it.
        if fs::read(&to).is_ok_and(|copied| copied == current) {
            continue;
        }
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        fs::write(&to, current).with_context(|| format!("writing {}", to.display()))?;
    }
    Ok(())
}

/// Deletes the files under `dir` that are not in `wanted`.
///
/// A crate that was renamed or removed would otherwise stay a workspace member,
/// because `members` is a glob.
fn remove_unwanted(copy: &Path, dir: &Path, wanted: &BTreeSet<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry
            .with_context(|| format!("reading an entry of {}", dir.display()))?
            .path();
        if path.is_dir() {
            remove_unwanted(copy, &path, wanted)?;
            continue;
        }
        let relative = path
            .strip_prefix(copy)
            .with_context(|| format!("{} is not under the copy", path.display()))?;
        if !wanted.contains(relative) {
            fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of one test's own, removed with the test.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(test: &str) -> Self {
            let name = format!("happenstance-in-copy-{test}-{}", std::process::id());
            let path = std::env::temp_dir().join(name);
            fs::create_dir(&path).expect("no earlier run has this process id");
            Self(path)
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            let parent = path.parent().expect("a path inside the scratch directory");
            fs::create_dir_all(parent).expect("the scratch directory is writable");
            fs::write(path, text).expect("the scratch directory is writable");
        }

        fn read(&self, path: &str) -> Option<String> {
            fs::read_to_string(self.0.join(path)).ok()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // Drop cannot report, and a leftover temporary directory harms nothing.
            drop(fs::remove_dir_all(&self.0));
        }
    }

    fn mirrored(scratch: &Scratch, listed: &str) {
        mirror(
            &scratch.0.join("root"),
            &scratch.0.join("copy"),
            &wanted(listed),
        )
        .expect("the copy is brought up to date");
    }

    /// The point of the copy: a run stopped halfway leaves it without its
    /// dev-dependencies, and the next run starts from the real manifests.
    #[test]
    fn a_manifest_the_last_run_left_changed_is_put_right() {
        let scratch = Scratch::new("manifest");
        scratch.write("root/a/Cargo.toml", "[dev-dependencies]\n");
        mirrored(&scratch, "a/Cargo.toml\0");
        scratch.write("copy/a/Cargo.toml", "");
        mirrored(&scratch, "a/Cargo.toml\0");
        assert_eq!(
            scratch.read("copy/a/Cargo.toml").as_deref(),
            Some("[dev-dependencies]\n")
        );
        assert_eq!(
            scratch.read("root/a/Cargo.toml").as_deref(),
            Some("[dev-dependencies]\n")
        );
    }

    #[test]
    fn a_file_that_matches_is_not_written_again() {
        let scratch = Scratch::new("untouched");
        scratch.write("root/lib.rs", "one");
        mirrored(&scratch, "lib.rs\0");
        let copied = scratch.0.join("copy/lib.rs");
        let long_ago = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
        fs::File::options()
            .write(true)
            .open(&copied)
            .and_then(|file| file.set_modified(long_ago))
            .expect("the copy's time can be set");
        mirrored(&scratch, "lib.rs\0");
        let modified = fs::metadata(&copied).and_then(|data| data.modified());
        assert_eq!(modified.expect("the copy is still there"), long_ago);
    }

    #[test]
    fn a_file_that_is_gone_leaves_the_copy_too() {
        let scratch = Scratch::new("gone");
        scratch.write("root/a/Cargo.toml", "a");
        scratch.write("root/b.rs", "b");
        mirrored(&scratch, "a/Cargo.toml\0b.rs\0");
        fs::remove_file(scratch.0.join("root/b.rs")).expect("it was just written");
        // `a` left git's list; `b.rs` is still on it, deleted but not staged.
        mirrored(&scratch, "b.rs\0");
        assert_eq!(scratch.read("copy/a/Cargo.toml"), None);
        assert_eq!(scratch.read("copy/b.rs"), None);
    }

    #[test]
    fn a_second_cargo_config_is_never_copied() {
        let paths = wanted(".cargo/config.toml\0Cargo.toml\0.bklg/x.md\0");
        assert_eq!(paths, BTreeSet::from([PathBuf::from("Cargo.toml")]));
    }
}
