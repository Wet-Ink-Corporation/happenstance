//! The gate's own tool stays small enough to read (#615).

use std::path::Path;
use std::{fs, io};

/// The most lines `xtask/src` may hold, tests included.
///
/// It held 41,829 before #615 and 37,705 after. A change that needs more room
/// removes something first, or raises this number and says why in its pull
/// request.
const LIMIT: usize = 38_000;

/// The lines of every Rust file under `dir`.
fn lines_under(dir: &Path) -> io::Result<usize> {
    let mut total = 0;
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            total += lines_under(&path)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            total += fs::read_to_string(&path)?.lines().count();
        }
    }
    Ok(total)
}

#[test]
fn the_tool_stays_inside_its_size_limit() -> io::Result<()> {
    let lines = lines_under(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))?;
    // A walk that reads nothing would pass any limit.
    assert!(
        lines > LIMIT / 2,
        "only {lines} lines found under xtask/src"
    );
    assert!(
        lines <= LIMIT,
        "xtask/src holds {lines} lines and the limit is {LIMIT}: remove a finished check, \
         or raise the limit in xtask/tests/size_limit.rs and say why"
    );
    Ok(())
}
