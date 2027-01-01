//! `cargo xtask site`: the documentation site, assembled and built.
//!
//! Four sources meet under `target/site/src`, and none of the result is
//! committed:
//!
//! - `site/` — templates, styles and the pages that only route (the landing
//!   page, the guide's index, the reference page). Presentation, not teaching.
//! - `docs/` — the narrative tree the gate compiles. Each page is rendered by
//!   [`render::guide_page`] into the guide section, placed by the need it
//!   declares, so the site cannot carry an example the gate has not compiled.
//! - `assets/brand/` — the artwork, copied rather than duplicated, and inlined
//!   by the templates so a wordmark takes the colour of the ground it lands on.
//! - `target/site-doc/doc` — a nightly rustdoc build of the workspace with
//!   scraped examples, served under `api/`.
//!
//! Then `zola build` (or `zola serve`). Zola refuses an internal link that does
//! not resolve, which is why a sibling-page link is rewritten to `@/`: the site
//! build is the check that the guide's cross-links still land.
//!
//! **Why the rustdoc build is nightly, and not in the gate.** Scraped examples
//! are `-Zrustdoc-scrape-examples`, which is unstable. The gate's own rustdoc
//! steps are the stable, `-D warnings` bar; this build is presentation, run by
//! `.github/workflows/pages.yml`, and a failure in it fails the site, not a
//! merge.

mod render;

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write as _};
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};

use crate::lint_narrative::TREE;
use crate::spec_trace::workspace_root;

/// Every page the site renders from `docs/`, in reading order.
///
/// It opens on the four background pages, for a reader new to event sourcing:
/// events, event sourcing and CQRS, aggregates, then DCB, each ending on a link
/// to the next and the last on the opening encounter.
///
/// From there the order is the application author's path: run something, see the whole
/// program, set it against the aggregate you arrived with, carry it into your
/// own domain, then the reasoning behind the write, then how to retry that
/// write safely, then how to rebuild what was derived from it, then how to make
/// one person's data in it unreadable, then which store
/// to deploy it on, which is where the edge developer joins, then how to
/// arrange several stores, sync edges and views into one app, then how to run
/// the store inside a Durable Object, then how to sync a device's store with a
/// central one, and how to let a device hold only part of that log, then how to
/// run it all in production and what the library leaves out, then the adapter
/// author's entry point and how that author passes the conformance suite, and last
/// the upgrade guides, oldest first, which only a reader on an older release
/// needs. It is written here rather than derived because an order is a
/// decision, and [`check_coverage`] is what keeps the list from falling behind
/// the tree.
const READING_ORDER: &[&str] = &[
    "event-driven-systems.md",
    "event-sourcing-and-cqrs.md",
    "aggregates.md",
    "what-is-dcb.md",
    "first-encounter.md",
    "read-the-worked-example.md",
    "boundary-not-aggregate.md",
    "carry-your-invariant.md",
    "append-conditions.md",
    "retry-a-command.md",
    "rebuild-a-read-model.md",
    "erase-personal-data.md",
    "choose-a-store.md",
    "choose-a-topology.md",
    "run-on-a-durable-object.md",
    "sync-a-device.md",
    "hold-part-of-a-log.md",
    "run-in-production.md",
    "what-is-left-out.md",
    "adapter-reading-order.md",
    "pass-conformance-suite.md",
    "upgrading-to-0-4.md",
    "upgrading-to-0-5.md",
    "upgrading-to-0-6.md",
    "upgrading-to-0-7.md",
    "upgrading-to-0-8.md",
    "upgrading-to-0-9.md",
    "upgrading-to-1-0.md",
];

/// Pages under `docs/` the site deliberately does not render, each with why.
const OFF_SITE: &[(&str, &str)] = &[(
    "text-fences.md",
    "a fixture for the gate's fence walk, whose `text` fence is deliberately \
     false about the library — it teaches the gate, not a reader",
)];

/// The tree's index. The site builds its own from the pages' declared needs.
const INDEX: &str = "README.md";

/// Programs the landing page shows: the page, which Rust fence on it (0-based),
/// and the name the template loads it by. Each must be followed by a `text`
/// fence holding what it prints.
const SNIPPETS: &[(&str, usize, &str)] = &[("first-encounter.md", 2, "refusal")];

/// What `cargo xtask site` was asked for.
struct Options {
    /// `zola serve` on a local port instead of a one-shot build.
    serve: bool,
    /// Build the rustdoc API section. Off with `--no-api`, for iterating on
    /// templates without a nightly workspace doc build each time.
    api: bool,
}

impl Options {
    /// Reads the flags after `site`. They arrive as `OsString`, from
    /// `std::env::args_os`, because `std::env::args` panics on an argument that
    /// is not Unicode; here that is an error naming the argument.
    fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Self> {
        let mut options = Self {
            serve: false,
            api: true,
        };
        for arg in args {
            let arg = arg
                .into_string()
                .map_err(|arg| anyhow!("an argument to site is not Unicode: {}", arg.display()))?;
            match arg.as_str() {
                "--serve" => options.serve = true,
                "--no-api" => options.api = false,
                other => bail!("unknown flag for site: {other}"),
            }
        }
        Ok(options)
    }
}

/// Assembles and builds the site, or serves it with `--serve`.
///
/// # Errors
///
/// When a `docs/` page is neither on the site nor excluded from it, when a page
/// cannot be rendered, when the nightly rustdoc build fails, or when `zola`
/// refuses the result — including a guide link that no longer lands.
pub(crate) fn run(args: impl IntoIterator<Item = OsString>) -> Result<()> {
    let options = Options::parse(args)?;
    let root = workspace_root()?;
    let out = root.join("target").join("site");
    let src = out.join("src");

    if src.exists() {
        fs::remove_dir_all(&src).with_context(|| format!("failed to clear {}", src.display()))?;
    }
    copy_tree(&root.join("site"), &src)?;
    copy_brand(
        &root.join("assets").join("brand"),
        &src.join("static").join("brand"),
    )?;
    write_guide(&root.join(TREE), &src.join("content").join("guide"))?;
    write_data(&root, &src.join("data"))?;
    if options.api {
        build_api(&root, &src.join("static").join("api"))?;
    }

    say(&format!("assembled {}", src.display()))?;
    let mut zola = Command::new("zola");
    zola.arg("--root").arg(&src);
    if options.serve {
        zola.arg("serve");
    } else {
        zola.arg("build")
            .arg("--output-dir")
            .arg(out.join("public"))
            .arg("--force");
    }
    let status = zola
        .status()
        .context("failed to launch `zola`; install it from https://www.getzola.org")?;
    if !status.success() {
        bail!("zola failed with {status}");
    }
    Ok(())
}

/// Every page name in `files` is in [`READING_ORDER`] or [`OFF_SITE`], exactly
/// once, and every name those lists hold is a file that exists.
///
/// # Errors
///
/// Names every page that is on neither list, on both, or listed but absent.
fn check_coverage(files: &[String]) -> Result<()> {
    let mut problems = Vec::new();
    for file in files.iter().filter(|file| *file != INDEX) {
        let on = READING_ORDER.contains(&file.as_str());
        let off = OFF_SITE.iter().any(|(name, _)| name == file);
        match (on, off) {
            (false, false) => problems.push(format!(
                "{TREE}/{file} is neither in the site's reading order nor excluded from it; \
                 add it to READING_ORDER or OFF_SITE in xtask/src/site.rs"
            )),
            (true, true) => problems.push(format!(
                "{TREE}/{file} is both in the reading order and excluded"
            )),
            _ => {}
        }
    }
    let listed = READING_ORDER
        .iter()
        .copied()
        .chain(OFF_SITE.iter().map(|(name, _)| *name));
    for name in listed {
        if !files.iter().any(|file| file == name) {
            problems.push(format!(
                "xtask/src/site.rs lists {TREE}/{name}, which does not exist"
            ));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        bail!("{}", problems.join("\n"))
    }
}

/// The Markdown file names directly under `dir`, sorted.
fn markdown_files(dir: &Path) -> Result<Vec<String>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("failed to read {}", dir.display()))? {
        let entry = entry.with_context(|| format!("failed to walk {}", dir.display()))?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .with_context(|| format!("a file name under {} is not UTF-8", dir.display()))?;
        let markdown = Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
        let kind = entry
            .file_type()
            .with_context(|| format!("failed to stat {}", entry.path().display()))?;
        if kind.is_file() && markdown {
            files.push(name.to_owned());
        }
    }
    files.sort();
    Ok(files)
}

/// Renders every page in [`READING_ORDER`] into the guide section.
///
/// # Errors
///
/// Also when a page links to a `docs/` page that does not exist (#547): the
/// renderer aims a link to a page off the site at its `blob/main` URL, which
/// Zola treats as external and does not check, so this is the only place a
/// typo'd or deleted page is caught.
fn write_guide(tree: &Path, guide: &Path) -> Result<()> {
    let present = markdown_files(tree)?;
    check_coverage(&present)?;
    create_dir(guide)?;
    for (index, file) in READING_ORDER.iter().enumerate() {
        let text = read(&tree.join(file))?;
        let page = render::guide_page(file, &text, index + 1, READING_ORDER)?;
        let missing = missing_tree_links(&page, &present);
        if !missing.is_empty() {
            bail!(
                "{TREE}/{file} links to {} in {TREE}/, which does not exist: {}",
                if missing.len() == 1 {
                    "a page"
                } else {
                    "pages"
                },
                missing.join(", ")
            );
        }
        write(&guide.join(file), &page)?;
    }
    Ok(())
}

/// Every `docs/` page a rendered guide page links to at its `blob/main` URL
/// that is not among `present`, the tree's markdown files.
fn missing_tree_links(page: &str, present: &[String]) -> Vec<String> {
    let prefix = format!("{}/{TREE}/", render::BLOB);
    let mut missing: Vec<String> = Vec::new();
    for (at, _) in page.match_indices(&prefix) {
        let rest = page.get(at + prefix.len()..).unwrap_or_default();
        let file: String = rest
            .chars()
            .take_while(|c| !matches!(c, ')' | '#' | '>' | '"' | '\'' | ' ' | '\n' | '\r'))
            .collect();
        if Path::new(&file)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            && !file.contains('/')
            && !present.contains(&file)
            && !missing.contains(&file)
        {
            missing.push(file);
        }
    }
    missing
}

/// Writes the facts and the landing page's programs the templates load.
///
/// `facts.json` is written by hand: its one value is a version string, and a
/// TOML basic string's escapes are JSON's for every character
/// [`render::toml_string`] emits.
fn write_data(root: &Path, data: &Path) -> Result<()> {
    let manifest = read(&root.join("Cargo.toml"))?;
    let version = render::workspace_version(&manifest)?;
    create_dir(&data.join("snippets"))?;
    write(
        &data.join("facts.json"),
        &format!("{{\"version\": {}}}\n", render::toml_string(&version)?),
    )?;
    for (file, index, name) in SNIPPETS {
        let text = read(&root.join(TREE).join(file))?;
        let (code, output) = render::rust_fence(&text, *index)
            .with_context(|| format!("{TREE}/{file}: the landing page's `{name}` program"))?;
        let output = output.with_context(|| {
            format!("{TREE}/{file}: the `{name}` program has no `text` fence after it")
        })?;
        write(&data.join("snippets").join(format!("{name}.rs")), &code)?;
        write(&data.join("snippets").join(format!("{name}.out")), &output)?;
    }
    Ok(())
}

/// The nightly workspace rustdoc build with scraped examples, copied to `api`.
///
/// `happenstance-cloudflare` is left out because it builds only for `wasm32`;
/// the reference page links docs.rs for it. `xtask` is tooling, not API. A
/// separate target directory keeps this build's nightly artefacts out of the
/// stable gate's fingerprints. (`happenstance-ladybug` is retired and outside
/// the workspace, ADR-0078, so `--workspace` no longer reaches it.)
fn build_api(root: &Path, api: &Path) -> Result<()> {
    let target = root.join("target").join("site-doc");
    // Cargo clears a crate's old pages before it runs rustdoc on it, and it does
    // so for each example it scrapes as well. A package with a library and a
    // binary of one name is scraped twice at once, so two threads delete the
    // same directory, and the loser fails the build (#633). With nothing there,
    // neither deletes. It also keeps a deleted crate's pages out of the site.
    let pages = target.join("doc");
    if pages.exists() {
        fs::remove_dir_all(&pages)
            .with_context(|| format!("failed to clear {}", pages.display()))?;
    }
    say("building the API with scraped examples (nightly)")?;
    let status = Command::new("cargo")
        .args([
            crate::NIGHTLY,
            "doc",
            "-Zunstable-options",
            "-Zrustdoc-scrape-examples",
            "--locked",
            "--workspace",
            "--exclude",
            "happenstance-cloudflare",
            "--exclude",
            "xtask",
            "--all-features",
            "--no-deps",
            "--target-dir",
        ])
        .arg(&target)
        .env("RUSTDOCFLAGS", "--cfg docsrs")
        .current_dir(root)
        .status()
        .with_context(|| format!("failed to launch `cargo {} doc`", crate::NIGHTLY))?;
    if !status.success() {
        bail!(
            "the nightly API build ({}) failed with {status}",
            crate::NIGHTLY
        );
    }
    copy_tree(&pages, api)
}

/// Copies the SVG artwork from `assets/brand/` — not the PNG, which is a raster
/// export the site has no use for.
fn copy_brand(from: &Path, to: &Path) -> Result<()> {
    create_dir(to)?;
    for entry in fs::read_dir(from).with_context(|| format!("failed to read {}", from.display()))? {
        let path = entry
            .with_context(|| format!("failed to walk {}", from.display()))?
            .path();
        if path.extension().is_some_and(|ext| ext == "svg") {
            let name = path.file_name().context("a directory entry has a name")?;
            fs::copy(&path, to.join(name))
                .with_context(|| format!("failed to copy {}", path.display()))?;
        }
    }
    Ok(())
}

/// Copies a directory tree, creating `to`.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    create_dir(to)?;
    for entry in fs::read_dir(from).with_context(|| format!("failed to read {}", from.display()))? {
        let entry = entry.with_context(|| format!("failed to walk {}", from.display()))?;
        let target = to.join(entry.file_name());
        let kind = entry
            .file_type()
            .with_context(|| format!("failed to stat {}", entry.path().display()))?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)
                .with_context(|| format!("failed to copy {}", entry.path().display()))?;
        }
    }
    Ok(())
}

fn create_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path).with_context(|| format!("failed to create {}", path.display()))
}

fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| format!("failed to read {}", path.display()))
}

fn write(path: &Path, text: &str) -> Result<()> {
    fs::write(path, text).with_context(|| format!("failed to write {}", path.display()))
}

/// One progress line, through a locked handle so a closed pipe is an error
/// rather than a panic.
fn say(line: &str) -> Result<()> {
    writeln!(io::stdout().lock(), "{line}").context("failed to write progress")
}

#[cfg(test)]
mod tests {
    use anyhow::Result;

    use std::ffi::OsString;

    use super::{
        INDEX, OFF_SITE, Options, READING_ORDER, check_coverage, markdown_files, missing_tree_links,
    };
    use crate::lint_narrative::TREE;
    use crate::site::render::BLOB;
    use crate::spec_trace::workspace_root;

    /// #547: a guide link to a `docs/` page that does not exist was rewritten
    /// to a `blob/main` URL, which Zola treats as external, so the build
    /// passed. The rendered page is where that URL is visible, so the check
    /// reads it there.
    #[test]
    fn a_link_to_a_missing_docs_page_is_named() {
        let page = format!(
            "See [the guide]({BLOB}/{TREE}/no-such-page.md#anchor), \
             [the readme]({BLOB}/{TREE}/README.md) and [the spec]({BLOB}/spec/SPECIFICATION.md)."
        );
        let present = names(&["README.md", "append-conditions.md"]);
        assert_eq!(
            missing_tree_links(&page, &present),
            vec![String::from("no-such-page.md")]
        );
    }

    #[test]
    fn a_link_to_a_present_docs_page_off_the_site_is_not_named() {
        let page = format!("[upgrade]({BLOB}/{TREE}/upgrading-to-0-8.md)");
        let present = names(&["upgrading-to-0-8.md"]);
        assert!(missing_tree_links(&page, &present).is_empty());
    }

    fn names(files: &[&str]) -> Vec<String> {
        files.iter().map(|file| (*file).to_owned()).collect()
    }

    fn every_listed() -> Vec<&'static str> {
        READING_ORDER
            .iter()
            .copied()
            .chain(OFF_SITE.iter().map(|(name, _)| *name))
            .chain([INDEX])
            .collect()
    }

    #[test]
    fn a_page_on_neither_list_fails_by_name() {
        let mut files = every_listed();
        files.push("new-page.md");
        let message = check_coverage(&names(&files))
            .err()
            .map(|err| format!("{err:#}"))
            .unwrap_or_default();
        assert!(message.contains("docs/new-page.md is neither"), "{message}");
    }

    #[test]
    fn a_listed_page_that_is_gone_fails_by_name() {
        let files: Vec<&str> = every_listed()
            .into_iter()
            .filter(|file| *file != "append-conditions.md")
            .collect();
        let message = check_coverage(&names(&files))
            .err()
            .map(|err| format!("{err:#}"))
            .unwrap_or_default();
        assert!(
            message.contains("lists docs/append-conditions.md, which does not exist"),
            "{message}"
        );
    }

    #[test]
    fn flags_parse_and_an_unknown_one_is_named() -> Result<()> {
        let options = Options::parse([OsString::from("--serve"), OsString::from("--no-api")])?;
        assert!(options.serve && !options.api);
        let message = Options::parse([OsString::from("--publish")])
            .err()
            .map(|err| format!("{err:#}"))
            .unwrap_or_default();
        assert!(message.contains("--publish"), "{message}");
        Ok(())
    }

    /// `std::env::args` panics on an argument that is not Unicode; the flags
    /// are read from `args_os` so that is an error instead.
    #[test]
    fn an_argument_that_is_not_unicode_is_refused_not_panicked_on() {
        #[cfg(windows)]
        let bad = {
            use std::os::windows::ffi::OsStringExt as _;
            OsString::from_wide(&[0xD800])
        };
        #[cfg(unix)]
        let bad = {
            use std::os::unix::ffi::OsStringExt as _;
            OsString::from_vec(vec![0xFF])
        };
        let message = Options::parse([bad])
            .err()
            .map(|err| format!("{err:#}"))
            .unwrap_or_default();
        assert!(message.contains("not Unicode"), "{message}");
    }

    #[test]
    fn the_real_tree_is_covered() -> Result<()> {
        let files = markdown_files(&workspace_root()?.join(TREE))?;
        check_coverage(&files)
    }

    /// The host every absolute link into the documentation site is spelled with.
    const SITE_HOST: &str = "wet-ink-corporation.github.io";

    /// The surfaces outside the site that link into it: the front doors a reader
    /// arrives through from crates.io, docs.rs and GitHub.
    const SITE_LINKERS: &[(&str, &str)] = &[
        ("Cargo.toml", include_str!("../../Cargo.toml")),
        ("README.md", include_str!("../../README.md")),
        (
            "crates/happenstance/src/lib.rs",
            include_str!("../../crates/happenstance/src/lib.rs"),
        ),
        (
            "crates/happenstance/src/domain.rs",
            include_str!("../../crates/happenstance/src/domain.rs"),
        ),
        (
            "crates/happenstance/README.md",
            include_str!("../../crates/happenstance/README.md"),
        ),
        (
            "crates/happenstance-core/README.md",
            include_str!("../../crates/happenstance-core/README.md"),
        ),
        (
            "crates/happenstance-core/src/store.rs",
            include_str!("../../crates/happenstance-core/src/store.rs"),
        ),
        (
            "crates/happenstance-testkit/README.md",
            include_str!("../../crates/happenstance-testkit/README.md"),
        ),
        (
            "crates/happenstance-sqlite/README.md",
            include_str!("../../crates/happenstance-sqlite/README.md"),
        ),
        (
            "crates/happenstance-postgres/README.md",
            include_str!("../../crates/happenstance-postgres/README.md"),
        ),
        (
            "crates/happenstance-neon/README.md",
            include_str!("../../crates/happenstance-neon/README.md"),
        ),
        (
            "crates/happenstance-cloudflare/README.md",
            include_str!("../../crates/happenstance-cloudflare/README.md"),
        ),
    ];

    /// `base_url` as `site/config.toml` declares it.
    fn base_url() -> &'static str {
        include_str!("../../site/config.toml")
            .lines()
            .find_map(|line| line.strip_prefix("base_url = \""))
            .and_then(|rest| rest.strip_suffix('"'))
            .expect("site/config.toml declares base_url on one line")
    }

    /// Every link into the site on `text` that the site would not serve: one off
    /// `base`, or one naming a guide page `pages` does not render.
    fn site_link_problems(surface: &str, text: &str, base: &str, pages: &[&str]) -> Vec<String> {
        let mut found = Vec::new();
        for (at, _) in text.match_indices(SITE_HOST) {
            // The scheme sits immediately before the host, or the link is
            // reported as it stands rather than joined to an earlier URL.
            let start = at
                .checked_sub("https://".len())
                .filter(|start| text.get(*start..at) == Some("https://"));
            let url: String = text[start.unwrap_or(at)..]
                .chars()
                .take_while(|c| !c.is_whitespace() && !matches!(c, ')' | '"' | '>' | '<'))
                .collect();
            let Some(path) = url.strip_prefix(base) else {
                found.push(format!("{surface}: {url} is not under base_url {base}"));
                continue;
            };
            // A fragment or query names a place on a page, not a page.
            let page = path.split(['#', '?']).next().unwrap_or(path);
            let served = match page.trim_matches('/') {
                "" | "guide" => true,
                rest => rest
                    .strip_prefix("guide/")
                    .is_some_and(|slug| pages.contains(&format!("{slug}.md").as_str())),
            };
            if !served {
                found.push(format!("{surface}: {url} names no page the site renders"));
            }
        }
        found
    }

    /// The guard the front door's absolute links rest on: each one is under the
    /// site's `base_url`, and each guide link names a page in `READING_ORDER`.
    #[test]
    fn every_link_into_the_site_names_a_page_it_renders() {
        let found: Vec<String> = SITE_LINKERS
            .iter()
            .flat_map(|(surface, text)| {
                site_link_problems(surface, text, base_url(), READING_ORDER)
            })
            .collect();
        assert!(found.is_empty(), "{found:?}");
        let linked = SITE_LINKERS
            .iter()
            .filter(|(_, text)| text.contains(SITE_HOST))
            .count();
        assert_eq!(
            linked,
            SITE_LINKERS.len(),
            "a front door stopped linking the site"
        );
    }

    /// The contract's store module names the adapter reading order by path, not
    /// by link: no link from a rustdoc page into `docs/` resolves in all three
    /// of the gate's rustdoc builds. Nothing else notices that page moving.
    #[test]
    fn every_docs_page_the_store_module_names_exists() -> Result<()> {
        let root = workspace_root()?;
        let named: Vec<&str> = include_str!("../../crates/happenstance-core/src/store.rs")
            .lines()
            .take_while(|line| line.starts_with("//!"))
            .flat_map(|line| line.split('`'))
            .filter(|span| span.starts_with("docs/"))
            .collect();
        assert!(!named.is_empty(), "the module stopped naming a docs page");
        for page in named {
            assert!(
                root.join(page).is_file(),
                "store.rs names {page}, which is gone"
            );
        }
        Ok(())
    }

    #[test]
    fn a_site_link_off_the_base_or_to_an_unrendered_page_is_rejected() {
        let base = "https://wet-ink-corporation.github.io/happenstance";
        let pages = ["first-encounter.md"];
        let good = "[a](https://wet-ink-corporation.github.io/happenstance/guide/first-encounter/)";
        let anchored =
            "[a](https://wet-ink-corporation.github.io/happenstance/guide/first-encounter/#try)";
        for link in [good, anchored] {
            assert!(
                site_link_problems("good", link, base, &pages).is_empty(),
                "{link}"
            );
        }

        let off_base = "[a](https://wet-ink-corporation.github.io/redkiln/)";
        let gone = "[a](https://wet-ink-corporation.github.io/happenstance/guide/retired/)";
        let insecure = "[a](https://x.dev) [b](http://wet-ink-corporation.github.io/happenstance/)";
        for (wrong, reason) in [
            (off_base, "is not under base_url"),
            (gone, "names no page"),
            (
                insecure,
                "wet-ink-corporation.github.io/happenstance/ is not under",
            ),
        ] {
            let found = site_link_problems("wrong", wrong, base, &pages);
            assert_eq!(found.len(), 1, "{wrong}: {found:?}");
            assert!(found[0].contains(reason), "{wrong}: {found:?}");
        }
    }
}
