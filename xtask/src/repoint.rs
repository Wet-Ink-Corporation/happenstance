//! `cargo xtask repoint`: move `path:line` citations after the lines they name move.
//!
//! The records cite code by line, about 2,100 times, and `spec-trace` and
//! `lints` fail when a citation stops resolving. They cannot say that a
//! citation still resolves but to the wrong line, and neither of them repairs
//! anything. This does: it reads how each file's lines moved since the base
//! commit out of `git diff`, and rewrites every citation that named a moved
//! line. What it cannot work out it lists, and then it exits failing, so the
//! list is not mistaken for a finished repair.
//!
//! Not a gate step. It is run by hand after an edit, and the gate's own checks
//! stay the judge of the result.
//!
//! # Why it can be run twice
//!
//! A citation is worth moving only from where the *base* put it. So each line
//! is paired with the line it was at the base commit, by its text with the
//! citation numbers erased, and the base's number is what gets moved. A second
//! run therefore computes the same answer and changes nothing. The script this
//! replaces moved whatever number it found, and a second run moved it twice.
//!
//! A line with no such pair was written on this branch, against the files as
//! they are now, and its numbers are its author's.
//!
//! When a citation already differs from the base **and** from where the move
//! would put it, there are two explanations: somebody corrected it by hand, or
//! an earlier run moved it and the file has changed again since. Only the author
//! knows which, so it is listed, and `--again` moves the whole list.
//!
//! # What it leaves alone
//!
//! - Text that quotes the past: [`FROZEN`], the released sections of the
//!   changelog, the specification's measured sections (the span `spec-trace`
//!   exempts for the same reason), and any line that names a commit beside its
//!   citation.
//! - The frontmatter of a decision. `lint-kb` freezes an accepted decision's
//!   `summary`, citations included; the body may have a citation repointed and
//!   nothing else, which is the one edit this makes there
//!   (`kb-governance-referent-not-reasoning-001`).
//! - Anything outside a comment in a `.rs` file. A string there may be a test's
//!   fixture, so it is listed rather than rewritten.
//!
//! # What it does not see
//!
//! Whether the citation was right to begin with: a wrong one is moved
//! faithfully. And a line edited in place, with as many lines as before, counts
//! as the same line, because a changed signature is still that signature.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::ops::Range;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::lint_kb::git;
use crate::spec_trace::{BARE_NAME_MAP, historical_span, workspace_root};

/// Repository-relative prefixes whose citations are never moved.
///
/// Records of what was true when they were written. Their line numbers name the
/// tree of that day, and moving one would make a true statement false.
const FROZEN: [&str; 15] = [
    "RUNBOOK.md",
    "HANDOVER.md",
    "REMEDIATION-HANDOVER.md",
    "SESSION-DECISIONS-",
    "references/",
    "experiments/",
    "benchmarks/",
    "runbook/log.md",
    "runbook/phases/",
    ".bklg/",
    ".redkiln/",
    ".temper/",
    // The rule about repointing, which quotes the stale ranges it was made for.
    ".kb/governance/rewrite-the-referent-never-the-reasoning.md",
    ".kb/_governance",
    ".kb/_intake",
];

const CHANGELOG: &str = "CHANGELOG.md";
const SPEC: &str = "spec/SPECIFICATION.md";

/// The context a refused write of this command's report carries.
const REPORTING: &str = "writing repoint's report";

/// What the command line asked for.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Options {
    /// The ref to compare against; `origin/main`, then `main`, when absent.
    base: Option<String>,
    /// Move a citation that was already changed on this branch.
    again: bool,
}

impl Options {
    /// Reads the arguments after the task's name.
    ///
    /// # Errors
    ///
    /// The complaint to print, for a flag this does not know or a `--base`
    /// with no ref after it.
    pub(crate) fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut options = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--again" => options.again = true,
                "--base" => options.base = Some(args.next().ok_or("--base needs a ref")?),
                other => return Err(format!("unknown flag for repoint: {other}")),
            }
        }
        Ok(options)
    }
}

/// Repoints every citation the working tree's moves since the base left behind.
///
/// # Errors
///
/// When git cannot answer, when a file cannot be read or written, or when at
/// least one citation is left for a person.
pub(crate) fn run(out: &mut impl io::Write, options: &Options) -> Result<()> {
    let root = workspace_root()?;
    let base = base_commit(&root, options.base.as_deref())?;
    writeln!(out, "  comparing against {base}").context(REPORTING)?;

    let moves = Moves::read(&root, &base)?;
    let changed: BTreeSet<String> = lines_of(&git(&root, &["diff", "--name-only", &base])?);
    let mut repointed = 0_usize;
    let mut by_hand = Vec::new();

    for path in lines_of(&git(&root, &["ls-files"])?) {
        if FROZEN.iter().any(|prefix| path.starts_with(prefix)) {
            continue;
        }
        // Binary, or deleted in the working tree: either way it cites nothing.
        let Ok(text) = fs::read_to_string(root.join(&path)) else {
            continue;
        };
        let before = if changed.contains(&path) {
            // A file the base does not have was written on this branch.
            match git(&root, &["show", &format!("{base}:{path}")]) {
                Ok(before) => before,
                Err(_) => continue,
            }
        } else {
            text.clone()
        };
        let repaired = repoint(&path, &before, &text, &moves, options.again);
        for line in &repaired.moved {
            writeln!(out, "  moved    {line}").context(REPORTING)?;
        }
        if repaired.text != text {
            fs::write(root.join(&path), &repaired.text)
                .with_context(|| format!("writing {path}"))?;
        }
        repointed += repaired.moved.len();
        by_hand.extend(repaired.by_hand);
    }

    for line in &by_hand {
        writeln!(out, "  by hand  {line}").context(REPORTING)?;
    }
    writeln!(out, "  {repointed} moved, {} left for you", by_hand.len()).context(REPORTING)?;
    if !by_hand.is_empty() {
        bail!(
            "repoint: {} citation(s) could not be moved, listed above",
            by_hand.len()
        );
    }
    Ok(())
}

/// The commit the working tree is compared against.
///
/// `origin/main` before `main`, the other way round from `lint-kb`: a local
/// `main` nobody has pulled would make every move since it look like this
/// branch's.
fn base_commit(root: &Path, named: Option<&str>) -> Result<String> {
    let refs: &[&str] = match &named {
        Some(named) => &[named],
        None => &["origin/main", "main"],
    };
    refs.iter()
        .find_map(|name| git(root, &["merge-base", name, "HEAD"]).ok())
        .map(|sha| sha.trim().to_owned())
        .with_context(|| {
            format!(
                "repoint: none of {} shares a commit with HEAD in this clone; pass --base <ref>",
                refs.join(", ")
            )
        })
}

/// One path a line, as a set.
fn lines_of(output: &str) -> BTreeSet<String> {
    output.lines().map(str::to_owned).collect()
}

/// One `@@` hunk of a diff with no context lines.
///
/// `old` and `new` are the lines replaced and their replacement, 1-based. An
/// empty side sits where the other side's lines went in or came out.
#[derive(Debug, PartialEq, Eq)]
struct Hunk {
    old: Range<usize>,
    new: Range<usize>,
}

/// How every file's lines moved since the base, and which files are gone.
#[derive(Debug, Default)]
struct Moves {
    /// Every path at the base, which is what the base's citations name.
    files: BTreeSet<String>,
    hunks: BTreeMap<String, Vec<Hunk>>,
    deleted: BTreeSet<String>,
}

/// What a cited path names.
#[derive(Debug, PartialEq, Eq)]
enum Named<'a> {
    File(&'a str),
    /// Several files carry the name, and the citation does not say which.
    Several(Vec<&'a str>),
    Nothing,
}

impl Moves {
    fn read(root: &Path, base: &str) -> Result<Self> {
        // The prefixes are spelled out because a user's git config can change
        // them, and `parse_hunks` reads the paths from behind `b/`.
        let diff = git(
            root,
            &[
                "-c",
                "core.quotePath=false",
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--no-renames",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                "--diff-filter=M",
                "-U0",
                base,
            ],
        )?;
        let gone = [
            "diff",
            "--name-only",
            "--no-renames",
            "--diff-filter=D",
            base,
        ];
        Ok(Self {
            files: lines_of(&git(root, &["ls-tree", "-r", "--name-only", base])?),
            hunks: parse_hunks(&diff),
            deleted: lines_of(&git(root, &gone)?),
        })
    }

    /// The file `cited` names, as written in `citing`.
    ///
    /// A whole path first. Then `src/main.rs` in the citing file's own crate,
    /// which is what a file in a crate means by it; a bare `main.rs` gets no such
    /// reading, because prose uses it for any crate's. Then the end of exactly
    /// one path. The specification has its own table for the bare names several
    /// crates share.
    fn named<'a>(&'a self, citing: &str, cited: &str) -> Named<'a> {
        let cited = if citing == SPEC {
            BARE_NAME_MAP
                .iter()
                .find(|(bare, _)| *bare == cited)
                .map_or(cited, |(_, path)| *path)
        } else {
            cited
        };
        if let Some(path) = self.files.get(cited) {
            return Named::File(path);
        }
        if cited.contains('/')
            && let Some(path) = Path::new(citing)
                .ancestors()
                .skip(1)
                .filter_map(|dir| dir.join(cited).to_str().map(|path| path.replace('\\', "/")))
                .find_map(|path| self.files.get(&path))
        {
            return Named::File(path);
        }
        let ends: Vec<&str> = self
            .files
            .iter()
            .map(String::as_str)
            .filter(|path| {
                path.strip_suffix(cited)
                    .is_some_and(|rest| rest.ends_with('/'))
            })
            .collect();
        match ends.as_slice() {
            [] => Named::Nothing,
            [only] => Named::File(only),
            _ => Named::Several(ends),
        }
    }

    /// Where `line` of `file` is now, or `None` when it was deleted or rewritten.
    fn line_now(&self, file: &str, line: usize) -> Option<usize> {
        if self.deleted.contains(file) {
            return None;
        }
        let (mut added, mut removed) = (0_usize, 0_usize);
        for hunk in self.hunks.get(file).into_iter().flatten() {
            if line < hunk.old.start {
                break;
            }
            if hunk.old.contains(&line) {
                // Edited in place: as many lines as before, so each kept its spot.
                return (hunk.old.len() == hunk.new.len())
                    .then(|| hunk.new.start + (line - hunk.old.start));
            }
            added += hunk.new.len();
            removed += hunk.old.len();
        }
        (line + added).checked_sub(removed)
    }

    /// Whether either end of `span` is anywhere but where it was.
    fn moves(&self, file: &str, span: Span) -> bool {
        self.span_now(file, span) != Some(span)
    }

    fn span_now(&self, file: &str, span: Span) -> Option<Span> {
        let first = self.line_now(file, span.first)?;
        let last = match span.last {
            Some(last) => Some(self.line_now(file, last)?),
            None => None,
        };
        Some(Span { first, last })
    }
}

/// The hunks of a `git diff -U0`, by the path each file has now.
fn parse_hunks(diff: &str) -> BTreeMap<String, Vec<Hunk>> {
    let mut hunks: BTreeMap<String, Vec<Hunk>> = BTreeMap::new();
    let mut path = None;
    // Lines of the current hunk still to come. Without the count, an added line
    // reading `++ b/x` would be taken for a file header.
    let mut body = 0_usize;
    for line in diff.lines() {
        if body > 0 && (line.starts_with('+') || line.starts_with('-')) {
            body -= 1;
        } else if let Some(name) = line.strip_prefix("+++ b/") {
            // Git ends the header with a tab when the path holds a space.
            path = Some(name.trim_end_matches('\t').to_owned());
        } else if let (Some(path), Some(hunk)) = (&path, parse_hunk(line)) {
            body = hunk.old.len() + hunk.new.len();
            hunks.entry(path.clone()).or_default().push(hunk);
        }
    }
    hunks
}

/// One `@@ -12,3 +12,5 @@` header.
fn parse_hunk(line: &str) -> Option<Hunk> {
    let mut sides = line.strip_prefix("@@ -")?.split(" @@").next()?.split(" +");
    let old = parse_side(sides.next()?)?;
    let new = parse_side(sides.next()?)?;
    Some(Hunk { old, new })
}

/// `12,3` as the lines it covers; a missing count is one.
fn parse_side(side: &str) -> Option<Range<usize>> {
    let (start, len) = match side.split_once(',') {
        Some((start, len)) => (start, len.parse().ok()?),
        None => (side, 1),
    };
    let start: usize = start.parse().ok()?;
    // An empty side names the line *before* the gap.
    let start = if len == 0 { start + 1 } else { start };
    Some(start..start + len)
}

/// The line or lines a citation names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    first: usize,
    last: Option<usize>,
}

/// A citation found on one line of text.
#[derive(Debug, PartialEq, Eq)]
struct Cited<'a> {
    path: &'a str,
    /// Where the numbers are in the line.
    at: Range<usize>,
    span: Span,
    /// The bytes between the two numbers, `-` or an en dash.
    dash: &'a str,
    /// A number that leans on the citation before it: `a.rs:3-9,40` or, later on
    /// the line, `` `:40` ``.
    follows: bool,
}

impl Cited<'_> {
    fn render(&self, span: Span) -> String {
        match span.last {
            Some(last) => format!("{}{}{last}", span.first, self.dash),
            None => span.first.to_string(),
        }
    }
}

/// Every citation on `line`, in order.
fn citations(line: &str) -> Vec<Cited<'_>> {
    let mut found: Vec<Cited<'_>> = Vec::new();
    for (mark, _) in line.match_indices([':', ',']) {
        let (before, rest) = line.split_at(mark);
        let own = rest.starts_with(':').then(|| path_ending(before)).flatten();
        let path = match (own, found.last()) {
            (Some(path), _) => path,
            // `:40` in backticks, or `,40` straight after the last number.
            (None, Some(last))
                if before.ends_with('`') && rest.starts_with(':')
                    || last.at.end == mark && rest.starts_with(',') =>
            {
                last.path
            }
            _ => continue,
        };
        let Some((span, dash, len)) = numbers(&rest[1..]) else {
            continue;
        };
        found.push(Cited {
            path,
            at: mark + 1..mark + 1 + len,
            span,
            dash,
            follows: own.is_none(),
        });
    }
    found
}

/// The file path `text` ends in, if it ends in one.
fn path_ending(text: &str) -> Option<&str> {
    let start = text
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-')))
        .map_or(0, |at| {
            at + text[at..].chars().next().map_or(0, char::len_utf8)
        });
    let path = &text[start..];
    let (stem, extension) = path.rsplit_once('.')?;
    let named = !stem.is_empty()
        && extension.starts_with(|c: char| c.is_ascii_alphabetic())
        && extension.chars().all(|c| c.is_ascii_alphanumeric());
    named.then_some(path)
}

/// The `12` or `12-20` that `text` starts with, its dash, and its length.
fn numbers(text: &str) -> Option<(Span, &str, usize)> {
    let (first, len) = number(text)?;
    let rest = &text[len..];
    for dash in ["-", "–"] {
        if let Some((last, last_len)) = rest.strip_prefix(dash).and_then(number) {
            let span = Span {
                first,
                last: Some(last),
            };
            return Some((span, &rest[..dash.len()], len + dash.len() + last_len));
        }
    }
    Some((Span { first, last: None }, "", len))
}

/// The number `text` starts with, and its length.
fn number(text: &str) -> Option<(usize, usize)> {
    let len = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    Some((text[..len].parse().ok()?, len))
}

/// `line` with the numbers of its citations erased, so a repair does not hide it.
fn without_numbers(line: &str) -> String {
    let mut erased = String::with_capacity(line.len());
    let mut from = 0;
    for cited in citations(line) {
        erased.push_str(&line[from..cited.at.start]);
        erased.push('#');
        from = cited.at.end;
    }
    erased.push_str(&line[from..]);
    erased
}

/// For each line of `now`, the line of `before` it is, citation numbers aside.
///
/// Lines with the same text are paired in order, and only when there are as many
/// of them on both sides: otherwise which is which is a guess.
fn pair_lines<'a>(before: &'a str, now: &str) -> Vec<Option<&'a str>> {
    // Most documents, and most of the time this would take otherwise.
    if before == now {
        return before.lines().map(Some).collect();
    }
    let mut was: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for line in before.lines() {
        was.entry(without_numbers(line)).or_default().push(line);
    }
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    let erased: Vec<String> = now.lines().map(without_numbers).collect();
    for line in &erased {
        *count.entry(line.clone()).or_default() += 1;
    }
    let mut taken: BTreeMap<&str, usize> = BTreeMap::new();
    erased
        .iter()
        .map(|line| {
            let candidates = was.get(line)?;
            if count.get(line) != Some(&candidates.len()) {
                return None;
            }
            let next = taken.entry(line).or_default();
            *next += 1;
            candidates.get(*next - 1).copied()
        })
        .collect()
}

/// One document after its citations were moved.
#[derive(Debug, Default)]
struct Repaired {
    text: String,
    /// `file:line  old -> new`, one per citation moved.
    moved: Vec<String>,
    /// `file:line  citation: why`, one per citation left.
    by_hand: Vec<String>,
}

/// Moves the citations of `path`, whose text was `before` at the base.
fn repoint(path: &str, before: &str, now: &str, moves: &Moves, again: bool) -> Repaired {
    let mut repaired = Repaired::default();
    let quiet = quoted_lines(path, now);
    let pairs = pair_lines(before, now);
    let code = Path::new(path).extension().is_some_and(|e| e == "rs");

    for ((index, line), was) in now.split_inclusive('\n').enumerate().zip(pairs) {
        let at = index + 1;
        let was = was.filter(|_| !quiet.contains(&at) && !names_a_commit(line));
        let mut from = 0;
        for (now, was) in citations(line)
            .into_iter()
            .zip(citations(was.unwrap_or_default()))
        {
            let shown = format!("{path}:{at}  {}:{}", now.path, now.render(now.span));
            let writable = !now.follows && (!code || line.trim_start().starts_with("//"));
            match verdict(moves, path, &was, now.span, again) {
                Verdict::Keep => {}
                Verdict::Hand(why) => repaired.by_hand.push(format!("{shown}: {why}")),
                Verdict::Move(span) if writable => {
                    repaired
                        .moved
                        .push(format!("{shown} -> {}", now.render(span)));
                    repaired.text.push_str(&line[from..now.at.start]);
                    repaired.text.push_str(&now.render(span));
                    from = now.at.end;
                }
                Verdict::Move(span) => {
                    let why = if now.follows {
                        "it leans on the citation before it"
                    } else {
                        "it is code, not a comment"
                    };
                    repaired
                        .by_hand
                        .push(format!("{shown}: now {}, but {why}", now.render(span)));
                }
            }
        }
        repaired.text.push_str(&line[from..]);
    }
    repaired
}

/// What to do with one citation.
#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Keep,
    Move(Span),
    Hand(String),
}

/// Decides one citation: `was` at the base, and naming `now` on this branch.
fn verdict(moves: &Moves, citing: &str, was: &Cited<'_>, now: Span, again: bool) -> Verdict {
    let untouched = now == was.span;
    match moves.named(citing, was.path) {
        Named::Nothing => Verdict::Keep,
        Named::Several(files) => {
            if untouched && files.iter().any(|file| moves.moves(file, was.span)) {
                Verdict::Hand(format!("{} files have that name", files.len()))
            } else {
                Verdict::Keep
            }
        }
        Named::File(file) => match moves.span_now(file, was.span) {
            Some(span) if span == now => Verdict::Keep,
            Some(span) if untouched || again => Verdict::Move(span),
            Some(span) => Verdict::Hand(format!(
                "changed on this branch already; --again makes it {}",
                was.render(span)
            )),
            None if !untouched => Verdict::Keep,
            None if moves.deleted.contains(file) => Verdict::Hand("the file is gone".to_owned()),
            None => Verdict::Hand("the line it names was deleted or rewritten".to_owned()),
        },
    }
}

/// The lines of a document that quote the past, or that `lint-kb` freezes.
fn quoted_lines(path: &str, text: &str) -> BTreeSet<usize> {
    if path == SPEC {
        return historical_span(text);
    }
    if path == CHANGELOG {
        // The first `## [` is `[Unreleased]`; everything from the second is out.
        let released = text
            .lines()
            .enumerate()
            .filter(|(_, line)| line.starts_with("## ["))
            .nth(1);
        return released.map_or_else(BTreeSet::new, |(index, _)| {
            (index + 1..=text.lines().count()).collect()
        });
    }
    if path.starts_with(".kb/decisions/") && text.starts_with("---") {
        let end = text.lines().skip(1).position(|line| line == "---");
        return end.map_or_else(BTreeSet::new, |index| (1..=index + 2).collect());
    }
    BTreeSet::new()
}

/// Whether a backticked commit id sits on `line`, as in `` `a.rs:3` at `d1100f8` ``.
fn names_a_commit(line: &str) -> bool {
    line.split('`').skip(1).step_by(2).any(|span| {
        (7..=40).contains(&span.len())
            && span
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            && span.bytes().any(|b| b.is_ascii_digit())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNNER: &str = "crates/a/src/runner.rs";

    /// A tree in which `runner.rs` gained three lines after line 10 and had
    /// lines 20 and 21 replaced by one.
    fn moves() -> Moves {
        let diff = "diff --git a/crates/a/src/runner.rs b/crates/a/src/runner.rs\n\
                    --- a/crates/a/src/runner.rs\n\
                    +++ b/crates/a/src/runner.rs\n\
                    @@ -10,0 +11,3 @@ fn before() {\n\
                    +one\n+two\n+++ b/not/a/header.rs\n\
                    @@ -20,2 +23 @@\n\
                    -old\n-old\n+new\n\
                    @@ -30 +32 @@\n\
                    -fn f()\n+fn f(a: u8)\n";
        Moves {
            files: [RUNNER, "crates/a/src/lib.rs", "crates/b/src/lib.rs"]
                .map(str::to_owned)
                .into(),
            hunks: parse_hunks(diff),
            deleted: BTreeSet::new(),
        }
    }

    /// `text` repointed, unchanged on this branch until now.
    fn once(path: &str, text: &str) -> Repaired {
        repoint(path, text, text, &moves(), false)
    }

    #[test]
    fn a_line_moves_by_what_was_added_and_removed_above_it() {
        let moves = moves();
        let now = |line| moves.line_now(RUNNER, line);
        assert_eq!(now(10), Some(10), "above every change");
        assert_eq!(now(11), Some(14), "below three added lines");
        assert_eq!(now(20), None, "rewritten");
        assert_eq!(now(22), Some(24), "three added, one lost");
        assert_eq!(now(30), Some(32), "edited in place");
        assert_eq!(moves.hunks.len(), 1, "an added line was read as a header");
    }

    #[test]
    fn a_deleted_block_does_not_shift_the_line_above_it() {
        let diff = "+++ b/crates/a/src/runner.rs\n@@ -5,2 +4,0 @@\n-a\n-b\n";
        let moves = Moves {
            hunks: parse_hunks(diff),
            ..moves()
        };
        assert_eq!(moves.line_now(RUNNER, 4), Some(4));
        assert_eq!(moves.line_now(RUNNER, 5), None);
        assert_eq!(moves.line_now(RUNNER, 7), Some(5));
    }

    #[test]
    fn a_whole_path_and_a_bare_name_both_move() {
        let done = once(
            "docs/a.md",
            "see `crates/a/src/runner.rs:11-15`,\r\nand `runner.rs:22` or src/runner.rs:10.\r\n",
        );
        assert_eq!(
            done.text,
            "see `crates/a/src/runner.rs:14-18`,\r\nand `runner.rs:24` or src/runner.rs:10.\r\n"
        );
        assert_eq!(done.moved.len(), 2);
        assert!(done.by_hand.is_empty(), "{:?}", done.by_hand);
    }

    /// The defect of the script this replaces: a second run moved it again.
    #[test]
    fn a_second_run_changes_nothing() {
        let before = "`runner.rs:11` and `runner.rs:22`\n";
        let first = once("docs/a.md", before);
        let second = repoint("docs/a.md", before, &first.text, &moves(), false);
        assert_eq!(second.text, first.text);
        assert!(second.moved.is_empty() && second.by_hand.is_empty());
    }

    #[test]
    fn a_line_written_on_this_branch_is_its_authors() {
        let done = repoint(
            "docs/a.md",
            "old text\n",
            "new, `runner.rs:11`\n",
            &moves(),
            false,
        );
        assert_eq!(done.text, "new, `runner.rs:11`\n");
        assert!(done.moved.is_empty() && done.by_hand.is_empty());
    }

    #[test]
    fn a_citation_changed_already_is_moved_only_when_told() {
        let (before, now) = ("`runner.rs:11`\n", "`runner.rs:12`\n");
        let kept = repoint("docs/a.md", before, now, &moves(), false);
        assert_eq!(kept.text, now);
        assert_eq!(
            kept.by_hand,
            ["docs/a.md:1  runner.rs:12: changed on this branch already; --again makes it 14"]
        );
        let again = repoint("docs/a.md", before, now, &moves(), true);
        assert_eq!(again.text, "`runner.rs:14`\n");
    }

    #[test]
    fn a_rewritten_line_is_listed_until_somebody_repoints_it() {
        let before = "`runner.rs:20`\n";
        let done = once("docs/a.md", before);
        assert_eq!(done.text, before);
        assert_eq!(
            done.by_hand,
            ["docs/a.md:1  runner.rs:20: the line it names was deleted or rewritten"]
        );
        let fixed = repoint("docs/a.md", before, "`runner.rs:23`\n", &moves(), false);
        assert!(fixed.by_hand.is_empty(), "{:?}", fixed.by_hand);
    }

    #[test]
    fn a_name_two_files_share_is_listed_only_if_one_of_them_moved() {
        let quiet = once("docs/a.md", "`lib.rs:5`\n");
        assert!(quiet.by_hand.is_empty());
        let mut moves = moves();
        moves.deleted.insert("crates/b/src/lib.rs".to_owned());
        let done = repoint("docs/a.md", "`lib.rs:5`\n", "`lib.rs:5`\n", &moves, false);
        assert_eq!(
            done.by_hand,
            ["docs/a.md:1  lib.rs:5: 2 files have that name"]
        );
    }

    /// `src/lib.rs` ends two paths here, and a file in crate `b` means its own.
    #[test]
    fn a_path_inside_the_citing_files_crate_is_that_crates() {
        let moves = moves();
        assert_eq!(
            moves.named("crates/b/tests/ui/x.rs", "src/lib.rs"),
            Named::File("crates/b/src/lib.rs")
        );
        assert!(matches!(
            moves.named("crates/b/tests/ui/x.rs", "lib.rs"),
            Named::Several(_)
        ));
        assert_eq!(moves.named("docs/a.md", "gone.rs"), Named::Nothing);
    }

    #[test]
    fn a_number_leaning_on_the_citation_before_it_is_listed() {
        let done = once("docs/a.md", "`runner.rs:11-12,22` and `:22`, at 3:15\n");
        assert_eq!(done.text, "`runner.rs:14-15,22` and `:22`, at 3:15\n");
        assert_eq!(done.by_hand.len(), 2, "{:?}", done.by_hand);
    }

    #[test]
    fn code_is_listed_and_its_comments_are_repaired() {
        let text = "    // `runner.rs:11`\n    let at = \"runner.rs:11\";\n";
        let done = once("xtask/src/x.rs", text);
        assert_eq!(
            done.text,
            "    // `runner.rs:14`\n    let at = \"runner.rs:11\";\n"
        );
        assert_eq!(
            done.by_hand,
            ["xtask/src/x.rs:2  runner.rs:11: now 14, but it is code, not a comment"]
        );
    }

    #[test]
    fn text_that_quotes_the_past_is_left_alone() {
        let released = "## [Unreleased]\n`runner.rs:11`\n## [0.1.0]\n`runner.rs:11`\n";
        assert_eq!(
            once(CHANGELOG, released).text,
            "## [Unreleased]\n`runner.rs:14`\n## [0.1.0]\n`runner.rs:11`\n"
        );
        let dated = "`runner.rs:11` at `d1100f8`\n";
        assert_eq!(once("docs/a.md", dated).text, dated);
    }

    /// `lint-kb` freezes an accepted summary, and lets only a citation move below.
    #[test]
    fn a_decision_keeps_its_frontmatter_and_every_word_of_its_body() {
        let atom = "---\nsummary: runner.rs:11\n---\nWe chose `runner.rs:11`.\n";
        assert_eq!(
            once(".kb/decisions/0001-a.md", atom).text,
            "---\nsummary: runner.rs:11\n---\nWe chose `runner.rs:14`.\n"
        );
    }

    #[test]
    fn repeated_lines_are_paired_in_order_or_not_at_all() {
        let before = "`runner.rs:11`\n`runner.rs:22`\n";
        assert_eq!(
            pair_lines(before, "`runner.rs:14`\n`runner.rs:24`\n"),
            [Some("`runner.rs:11`"), Some("`runner.rs:22`")]
        );
        assert_eq!(pair_lines(before, "`runner.rs:14`\n"), [None]);
    }

    #[test]
    fn the_flags_parse_in_any_order() {
        let parse = |args: &[&str]| Options::parse(args.iter().map(|arg| (*arg).to_owned()));
        assert_eq!(
            parse(&["--again", "--base", "v1"]),
            Ok(Options {
                base: Some("v1".to_owned()),
                again: true
            })
        );
        assert_eq!(parse(&["--base"]), Err("--base needs a ref".to_owned()));
        assert_eq!(
            parse(&["--write"]),
            Err("unknown flag for repoint: --write".to_owned())
        );
    }
}
