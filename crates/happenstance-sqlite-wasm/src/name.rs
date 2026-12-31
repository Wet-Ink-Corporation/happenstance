//! Which names SQLite takes for a file.

/// Whether SQLite opens a file by this name in the storage it is told to use.
///
/// The others all open, and lose what is written to them. An empty name is a
/// temporary database and `:memory:` is one in memory. A name that starts with
/// `file:` is a URI, which can ask for either.
pub(crate) fn is_a_file(name: &str) -> bool {
    !name.is_empty() && name != ":memory:" && !name.starts_with("file:")
}

#[cfg(test)]
mod tests {
    use super::is_a_file;

    /// Rejects a check that lets a log go to memory, where every append
    /// succeeds and nothing is there after a reload.
    #[test]
    fn a_name_that_opens_no_file_is_refused() {
        for name in [
            "",
            ":memory:",
            "file:orders.db?mode=memory",
            "file::memory:",
        ] {
            assert!(!is_a_file(name), "{name:?} opens no file");
        }
        for name in ["orders.db", "orders?mode=memory.db", "memory", "profile:1"] {
            assert!(is_a_file(name), "{name:?} is a file");
        }
    }
}
