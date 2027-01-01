//! Keeping a batch's own SQL from ending the transaction it runs in.

use rusqlite::{Transaction, params_from_iter};

use super::{SqliteBatch, SqliteProjectionStoreError};

/// Replays every queued statement, in the order it was pushed.
///
/// # Errors
///
/// SQLite refused one, or one would end the transaction. The caller then leaves
/// without its commit, which undoes the statements before it.
pub(super) fn apply(
    transaction: &Transaction<'_>,
    batch: &SqliteBatch,
) -> Result<(), SqliteProjectionStoreError> {
    for statement in batch.statements() {
        let ends = || SqliteProjectionStoreError::EndsTransaction(statement.sql().to_owned());
        // A commit has to be seen before it runs, because nothing undoes it.
        if commits(statement.sql()) {
            return Err(ends());
        }
        transaction.execute(statement.sql(), params_from_iter(statement.params()))?;
        // A rollback has undone this batch's rows and nothing else. Stopping here
        // keeps the checkpoint from moving without them.
        if transaction.is_autocommit() {
            return Err(ends());
        }
    }
    Ok(())
}

/// Whether `sql` is a `COMMIT`, or an `END`, which is another word for it.
///
/// Read from the text. The driver offers `Statement::readonly`, which is true
/// for a `COMMIT`, but also for a `SELECT` and for `PRAGMA defer_foreign_keys`,
/// and a batch may hold those.
fn commits(sql: &str) -> bool {
    let word = first_word(sql);
    word.eq_ignore_ascii_case("COMMIT") || word.eq_ignore_ascii_case("END")
}

/// The word a statement starts with, past what SQLite skips: white space, empty
/// statements, comments, and a byte order mark.
fn first_word(sql: &str) -> &str {
    let mut rest = sql;
    loop {
        // SQLite takes a vertical tab as white space after another space.
        rest = rest.trim_start_matches([' ', '\t', '\n', '\x0b', '\x0c', '\r', ';', '\u{feff}']);
        let comment = if let Some(line) = rest.strip_prefix("--") {
            line.split_once('\n')
        } else if let Some(block) = rest.strip_prefix("/*") {
            block.split_once("*/")
        } else {
            break;
        };
        // A comment that never ends takes the rest of the text with it.
        rest = comment.map_or("", |(_, after)| after);
    }
    rest.split(|letter: char| !letter.is_ascii_alphabetic())
        .next()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{commits, first_word};

    #[test]
    fn the_first_word_is_found_past_everything_sqlite_skips() {
        for (sql, word) in [
            ("COMMIT", "COMMIT"),
            ("end;", "end"),
            (" ;; \t\r\n\x0b\x0cCOMMIT", "COMMIT"),
            ("-- COMMIT\nSELECT 1", "SELECT"),
            ("/* a -- b */COMMIT/* c */", "COMMIT"),
            // SQLite's block comments do not nest, unlike PostgreSQL's.
            ("/* /* */ COMMIT", "COMMIT"),
            ("-- to the end", ""),
            ("/* to the end", ""),
            ("", ""),
        ] {
            assert_eq!(first_word(sql), word, "{sql:?}");
        }
    }

    #[test]
    fn only_a_whole_word_commits() {
        assert!(commits("Commit"));
        assert!(commits("END TRANSACTION"));
        for sql in [
            "SELECT 'COMMIT'",
            "ENDING",
            "INSERT INTO commits VALUES (1)",
        ] {
            assert!(!commits(sql), "{sql:?}");
        }
    }
}
