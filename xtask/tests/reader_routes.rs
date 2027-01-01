//! The routes a reader takes through the documentation are still one link long.
//!
//! Zola already fails on a link whose page or heading is gone. It can't tell that
//! a link was deleted, or moved out of the section a reader is in when they need
//! it. These were walks for a person (#191, #194, #197). The owner kept one for a
//! person, whether anybody notices the way in, and gave the rest to this file.

#[cfg(test)]
mod routes {
    use std::fs;
    use std::path::{Path, PathBuf};

    /// Where the published site lives, as the crates' documentation links to it.
    const SITE: &str = "https://wet-ink-corporation.github.io/happenstance/";

    /// One link a reader needs, where they need it, and where it must land.
    struct Route {
        /// The question the reader has.
        asks: &'static str,
        /// The file they are reading, from the repository's root.
        from: &'static str,
        /// The heading they are under.
        under: &'static str,
        /// The page that answers, in `docs/`.
        to: &'static str,
        /// The heading it answers under, spelled as the page spells it.
        lands_on: &'static str,
    }

    const ROUTES: &[Route] = &[
        Route {
            asks: "is \"dynamic\" a polite word for unstructured?",
            from: "docs/first-encounter.md",
            under: "### Try it wrong, then put it back",
            to: "carry-your-invariant.md",
            lands_on: "## Tag, query, fold, guard",
        },
        Route {
            asks: "is this a modelling technique or a routing technique?",
            from: "docs/first-encounter.md",
            under: "### Try it wrong, then put it back",
            to: "carry-your-invariant.md",
            lands_on: "## Where your streams went",
        },
        Route {
            asks: "why does this error exist, and why are there two traits?",
            from: "crates/happenstance-core/src/store.rs",
            under: "## Import one flavour, not both",
            to: "adapter-reading-order.md",
            lands_on: "# What to read before you write an adapter",
        },
    ];

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    fn read(path: &str) -> String {
        fs::read_to_string(root().join(path)).expect("the file is in the tree")
    }

    fn is_rust(path: &str) -> bool {
        Path::new(path).extension().is_some_and(|ext| ext == "rs")
    }

    /// The Markdown in `text`: a Rust file's `//!` comment without its markers, or
    /// a page as it stands.
    fn document<'a>(path: &str, text: &'a str) -> Vec<&'a str> {
        text.lines()
            .filter_map(|line| {
                if is_rust(path) {
                    let rest = line.strip_prefix("//!")?;
                    Some(rest.strip_prefix(' ').unwrap_or(rest))
                } else {
                    Some(line)
                }
            })
            .collect()
    }

    /// `text` without its HTML comments and code spans. A link in either is not one
    /// that anybody can follow.
    fn readable(text: &str) -> String {
        let mut parts = text.split("<!--");
        let mut shown = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            shown.push_str(part.split_once("-->").map_or("", |(_, after)| after));
        }
        shown.split('`').step_by(2).collect()
    }

    /// The [`document`] with every fenced block left out. A heading or a link
    /// inside a fence is an example, and nobody can follow it.
    fn prose<'a>(path: &str, text: &'a str) -> Vec<&'a str> {
        let mut fenced = false;
        document(path, text)
            .into_iter()
            .filter(|line| {
                let edge = line.starts_with("```");
                fenced ^= edge;
                !edge && !fenced
            })
            .collect()
    }

    /// The links between the heading `under` and the next one.
    fn links_under(lines: &[&str], under: &str) -> Vec<String> {
        let section: Vec<&str> = lines
            .iter()
            .skip_while(|line| **line != under)
            .skip(1)
            .take_while(|line| !line.starts_with('#'))
            .copied()
            .collect();
        readable(&section.join("\n"))
            .split("](")
            .skip(1)
            .filter_map(|rest| rest.split_once(')'))
            .map(|(target, _)| target.to_owned())
            .collect()
    }

    /// The fragment for `heading`, as GitHub and Zola both spell it. They differ
    /// on punctuation inside a word, and Zola's own link check catches that.
    fn fragment(heading: &str) -> String {
        heading
            .trim_start_matches('#')
            .trim()
            .to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-'))
            .map(|c| if c == ' ' { '-' } else { c })
            .collect()
    }

    /// What is wrong with `route`, given the page it starts on and the page it
    /// should reach, or `None` if one link does it.
    fn problem(route: &Route, from: &str, to: &str) -> Option<String> {
        let Route {
            asks,
            under,
            lands_on,
            ..
        } = route;
        if !prose(route.to, to).contains(lands_on) {
            return Some(format!("{asks} {} has no heading `{lands_on}`", route.to));
        }
        // The top of a page needs no fragment, and a heading further down does:
        // landing at the top leaves the reader to search for it.
        let anchor = if lands_on.starts_with("# ") {
            String::new()
        } else {
            format!("#{}", fragment(lands_on))
        };
        let wanted = if is_rust(route.from) {
            let page = route.to.trim_end_matches(".md");
            format!("{SITE}guide/{page}/{anchor}")
        } else {
            format!("{}{anchor}", route.to)
        };
        let links = links_under(&prose(route.from, from), under);
        (!links.contains(&wanted)).then(|| {
            format!(
                "{asks} `{under}` in {} links {links:?} and not {wanted}",
                route.from
            )
        })
    }

    #[test]
    fn each_second_question_is_one_link_from_its_answer() {
        let problems: Vec<String> = ROUTES
            .iter()
            .filter_map(|route| {
                let to = read(&format!("docs/{}", route.to));
                problem(route, &read(route.from), &to)
            })
            .collect();
        assert!(problems.is_empty(), "{problems:#?}");
    }

    /// The paragraph that offers the guide, if `text` has one between its title and
    /// the first heading or program after it. Further down, a reader has to scroll
    /// to find it.
    fn offer(path: &str, text: &str) -> Option<String> {
        let opening: Vec<&str> = document(path, text)
            .into_iter()
            .skip_while(|line| line.starts_with("# ") || line.is_empty())
            .take_while(|line| !line.starts_with('#') && !line.starts_with("```"))
            .collect();
        readable(&opening.join("\n"))
            .split("\n\n")
            .find(|paragraph| paragraph.contains(&format!("]({SITE})")))
            .map(str::to_owned)
    }

    /// The crate's page on crates.io is its README, and its page on docs.rs is its
    /// root. A reader may open either, so both make the same offer.
    #[test]
    fn both_front_pages_open_by_offering_the_guide() {
        let front = |path: &str| offer(path, &read(path));
        let readme = front("crates/happenstance/README.md");
        assert!(readme.is_some(), "the README doesn't open with the guide");
        assert_eq!(readme, front("crates/happenstance/src/lib.rs"));
    }

    #[test]
    fn an_offer_below_the_opening_is_not_one() {
        let guide = format!("The guide is [here]({SITE}).");
        let page = |opening: &str| format!("# A crate\n\nWhat it does.\n\n{opening}{guide}\n");
        assert_eq!(offer("README.md", &page("")), Some(guide.clone()));
        for below in [
            "```\ncode();\n```\n\n",
            "# Another part\n\n",
            "## A part\n\n",
            "<!-- -->\n\n<!-- ",
        ] {
            assert_eq!(offer("README.md", &page(below)), None, "{below}");
        }
    }

    /// The ways a route breaks that leave every link in the tree working.
    #[test]
    fn a_route_that_lost_its_link_is_named() {
        const PAGE: &str = "# A page\n\n## Here\n\n[an answer](there.md#the-answer)\n\n## Later\n";
        const ANSWER: &str = "# There\n\n## The answer\n";
        let route = Route {
            asks: "why?",
            from: "docs/a-page.md",
            under: "## Here",
            to: "there.md",
            lands_on: "## The answer",
        };
        assert_eq!(problem(&route, PAGE, ANSWER), None);
        for (broken, from, to) in [
            (
                "the link is gone",
                PAGE.replace("[an answer](there.md#the-answer)", "text"),
                ANSWER,
            ),
            (
                "the link moved to another section",
                PAGE.replace("## Here", "## Here\n\n## Elsewhere"),
                ANSWER,
            ),
            (
                "the link stops at the top of the page",
                PAGE.replace("#the-answer", ""),
                ANSWER,
            ),
            (
                "the link is inside an example",
                PAGE.replace("[an", "```text\n[an")
                    .replace("answer)", "answer)\n```"),
                ANSWER,
            ),
            (
                "the link is commented out",
                PAGE.replace("[an", "<!-- [an")
                    .replace("answer)", "answer) -->"),
                ANSWER,
            ),
            (
                "the link is a code span",
                PAGE.replace("[an", "`[an").replace("answer)", "answer)`"),
                ANSWER,
            ),
            (
                "the section was renamed",
                PAGE.replace("## Here", "## There"),
                ANSWER,
            ),
            (
                "the answer's heading is gone",
                PAGE.to_owned(),
                "# There\n\n```text\n## The answer\n```\n",
            ),
        ] {
            assert!(problem(&route, &from, to).is_some(), "{broken}");
        }
    }
}
