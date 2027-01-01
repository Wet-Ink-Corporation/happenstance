//! Reading `Cargo.toml` files for the checks that hold something to one.
//!
//! Each check used to scan lines for the one key it needed, and each scanner
//! then had to say which valid TOML it could not see. `toml` reads all of it.

use anyhow::{Context, Result};
use toml::{Table, Value};

/// `text`, the manifest at `rel`, as a table.
///
/// # Errors
///
/// When `text` is not valid TOML.
pub(crate) fn parse(rel: &str, text: &str) -> Result<Table> {
    text.parse()
        .with_context(|| format!("{rel} is not valid TOML"))
}

/// The value reached by following `path`, one key per level, or `None` when any
/// of them is absent.
pub(crate) fn at<'t>(manifest: &'t Table, path: &[&str]) -> Option<&'t Value> {
    let (first, rest) = path.split_first()?;
    rest.iter()
        .try_fold(manifest.get(*first)?, |value, key| value.get(*key))
}

/// [`at`], when the value there is a string.
pub(crate) fn string_at<'t>(manifest: &'t Table, path: &[&str]) -> Option<&'t str> {
    at(manifest, path)?.as_str()
}

/// The strings of the array at `path`; none when there is no array there.
pub(crate) fn strings_at(manifest: &Table, path: &[&str]) -> Vec<String> {
    at(manifest, path)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str().map(str::to_owned))
        .collect()
}

/// The version a dependency entry asks for, in either spelling: `"1"` or
/// `{ version = "1" }`.
pub(crate) fn requirement(entry: &Value) -> Option<&str> {
    entry
        .as_str()
        .or_else(|| entry.get("version").and_then(Value::as_str))
}

#[cfg(test)]
mod tests {
    use anyhow::Result;

    use super::{at, parse, requirement, string_at, strings_at};

    #[test]
    fn a_path_is_followed_through_every_spelling_of_a_table() -> Result<()> {
        for text in [
            "[package]\nversion.workspace = true\n",
            "[package]\nversion = { workspace = true }\n",
            "[package.version]\nworkspace = true # inherited\n",
        ] {
            let manifest = parse("Cargo.toml", text)?;
            let inherits = at(&manifest, &["package", "version", "workspace"]);
            assert_eq!(inherits.and_then(toml::Value::as_bool), Some(true));
            assert_eq!(string_at(&manifest, &["package", "version"]), None);
            assert_eq!(at(&manifest, &["package", "version", "path"]), None);
        }
        Ok(())
    }

    #[test]
    fn an_array_gives_its_strings_and_anything_else_gives_none() -> Result<()> {
        let manifest = parse("Cargo.toml", "[features]\na = [\n \"b\", # c\n 'd']\n")?;
        assert_eq!(strings_at(&manifest, &["features", "a"]), ["b", "d"]);
        assert!(strings_at(&manifest, &["features"]).is_empty());
        Ok(())
    }

    #[test]
    fn a_requirement_is_read_in_both_spellings() -> Result<()> {
        let manifest = parse(
            "Cargo.toml",
            "bare = \"1\"\ntable = { version = \"2\" }\nlocal = { path = \"x\" }\n",
        )?;
        let read = |name: &str| manifest.get(name).and_then(requirement);
        assert_eq!(
            [read("bare"), read("table"), read("local")],
            [Some("1"), Some("2"), None]
        );
        Ok(())
    }

    #[test]
    fn what_is_not_toml_is_an_error_naming_the_file() {
        let problem = parse("crates/x/Cargo.toml", "[workspace]\nexclude = [\"a\"\n")
            .err()
            .map(|err| format!("{err:#}"))
            .unwrap_or_default();
        assert!(problem.contains("crates/x/Cargo.toml"), "{problem}");
    }
}
