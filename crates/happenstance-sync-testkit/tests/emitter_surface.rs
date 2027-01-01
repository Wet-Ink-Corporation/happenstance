//! The emitters this crate promises, held to a list written down here (#720).
//!
//! An adapter names an emitter in its own tests (`emit = …::emit_ingest_wasm`),
//! so renaming or removing one breaks that adapter. CF-41 pins the event-store
//! testkit's emitters this way; ADR-0127 found that nothing pinned these.
//!
//! A rename edits the definition and every in-tree caller together, so neither
//! a compile nor a list derived from the source would notice it. Only a list
//! kept apart does, which is why [`PROMISED`] is not computed.
//!
//! Host only, because it reads `src/`.
#![cfg(not(target_arch = "wasm32"))]

use std::io;
use std::path::Path;

/// Every emitter an adapter may name.
///
/// Taking a name out is a major release of this crate. Adding one is a minor.
const PROMISED: [&str; 13] = [
    "emit_ingest_blocking",
    "emit_ingest_tokio",
    "emit_ingest_wasm",
    "emit_restore_blocking",
    "emit_restore_tokio",
    "emit_sync_blocking",
    "emit_sync_model_blocking",
    "emit_sync_model_tokio",
    "emit_sync_tokio",
    "emit_sync_wasm",
    "emit_write_group_blocking",
    "emit_write_group_tokio",
    "emit_write_group_wasm",
];

/// One exported macro, as its source declares it.
struct Exported {
    name: String,
    hidden: bool,
}

/// Every `#[macro_export]` macro in `source`.
///
/// The attributes are the unbroken run of attribute and comment lines above
/// `macro_rules!`, so a `#[doc(hidden)]` above the doc comment counts too.
fn exported_in(source: &str) -> Vec<Exported> {
    let lines: Vec<&str> = source.lines().map(str::trim).collect();
    let mut found = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        let Some(name) = line
            .strip_prefix("macro_rules! ")
            .and_then(|rest| rest.split_whitespace().next())
        else {
            continue;
        };
        let attributes: Vec<&str> = lines
            .iter()
            .take(at)
            .rev()
            .take_while(|l| l.starts_with("#[") || l.starts_with("//"))
            .filter(|l| l.starts_with("#["))
            .copied()
            .collect();
        if attributes.iter().any(|a| a.starts_with("#[macro_export")) {
            found.push(Exported {
                name: name.to_owned(),
                hidden: attributes.iter().any(|a| a.contains("doc(hidden)")),
            });
        }
    }
    found
}

/// Every exported macro under `dir`, its subdirectories included.
fn exported_under(dir: &Path) -> io::Result<Vec<Exported>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            found.extend(exported_under(&path)?);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.extend(exported_in(&std::fs::read_to_string(&path)?));
        }
    }
    Ok(found)
}

/// What is wrong with `exported`, one line for each fault.
fn violations(exported: &[Exported]) -> Vec<String> {
    let mut wrong = Vec::new();
    for promised in PROMISED {
        if !exported.iter().any(|m| m.name == promised) {
            wrong.push(format!(
                "`{promised}` is promised and no longer ships: removing or renaming it is a major \
                 release of this crate"
            ));
        }
    }
    for m in exported {
        if m.name.starts_with("emit_") && !PROMISED.contains(&m.name.as_str()) {
            wrong.push(format!(
                "`{}` ships and is not in `PROMISED`: add it, which is a minor release",
                m.name
            ));
        }
        if m.name.starts_with("__") != m.hidden {
            wrong.push(format!(
                "`{}` breaks the rule that `__` means not promised: a `__` name carries \
                 `#[doc(hidden)]`, and no other name does",
                m.name
            ));
        }
    }
    wrong
}

#[test]
fn the_promised_emitters_are_exactly_the_pinned_list() -> io::Result<()> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let wrong = violations(&exported_under(&src)?);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

/// The negative control: a renamed emitter, a hidden one and a rendered `__`
/// name are each refused, and nothing else is.
#[test]
fn a_renamed_a_hidden_and_a_rendered_private_name_are_refused() {
    let source: Vec<String> = PROMISED
        .into_iter()
        .chain(["__rule_names"])
        .map(|name| {
            let (attribute, name) = match name {
                "emit_ingest_wasm" => ("", "emit_ingest_browser"),
                "emit_sync_tokio" => ("#[doc(hidden)]\n/// Documented.\n", name),
                _ => ("", name),
            };
            format!("{attribute}#[macro_export]\nmacro_rules! {name} {{\n}}\n")
        })
        .collect();

    let wrong = violations(&exported_in(&source.concat()));
    assert_eq!(wrong.len(), 4, "{wrong:#?}");
    for expected in [
        "`emit_ingest_wasm` is promised and no longer ships",
        "`emit_ingest_browser` ships and is not in `PROMISED`",
        "`emit_sync_tokio` breaks the rule",
        "`__rule_names` breaks the rule",
    ] {
        assert!(
            wrong.iter().any(|w| w.starts_with(expected)),
            "nothing said {expected:?}: {wrong:#?}"
        );
    }
}
