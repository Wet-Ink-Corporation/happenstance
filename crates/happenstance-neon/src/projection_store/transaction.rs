//! Keeping a batch's own SQL from ending the transaction it runs in.
//!
//! The endpoint runs the batch and the checkpoint guard as one transaction, and
//! the guard undoes the batch by failing. It can undo nothing that a `COMMIT`
//! before it has already stored. `happenstance-postgres` has the same check, and
//! no adapter may depend on another.

/// Whether `sql` commits, rolls back or hands over the open transaction.
///
/// Read from the first words, because asking the server means running it. A
/// function or a `DO` block cannot end a transaction it did not start, so these
/// are all the statements that can. A rollback to a savepoint does not. A
/// prepared statement with the name `transaction` is taken for one that does.
pub(super) fn ends_transaction(sql: &str) -> bool {
    let (first, rest) = next_word(sql);
    match first.to_ascii_uppercase().as_str() {
        "COMMIT" | "END" | "ABORT" => true,
        "PREPARE" => is(next_word(rest).0, "TRANSACTION"),
        "ROLLBACK" => {
            let (second, rest) = next_word(rest);
            let target = if is(second, "WORK") || is(second, "TRANSACTION") {
                next_word(rest).0
            } else {
                second
            };
            !is(target, "TO")
        }
        _ => false,
    }
}

const fn is(word: &str, keyword: &str) -> bool {
    word.eq_ignore_ascii_case(keyword)
}

/// The next word of `sql` and what follows it, past white space, comments and
/// empty statements. The word is empty when something else comes first.
fn next_word(sql: &str) -> (&str, &str) {
    let mut rest = sql;
    loop {
        rest = rest.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c', ';']);
        rest = if let Some(line) = rest.strip_prefix("--") {
            line.trim_start_matches(|character| !matches!(character, '\n' | '\r'))
        } else if let Some(body) = rest.strip_prefix("/*") {
            after_block_comment(body).unwrap_or_default()
        } else {
            break;
        };
    }
    let end = rest
        .find(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .unwrap_or(rest.len());
    rest.split_at_checked(end).unwrap_or((rest, ""))
}

/// What follows the block comment that `body` is inside, or `None` if it never
/// ends. PostgreSQL's comments nest.
fn after_block_comment(body: &str) -> Option<&str> {
    let mut depth = 1_usize;
    let mut rest = body;
    while depth > 0 {
        let close = rest.find("*/")?;
        let open = rest.find("/*").filter(|open| *open < close);
        depth = match open {
            Some(_) => depth.saturating_add(1),
            None => depth.saturating_sub(1),
        };
        rest = rest.get(open.unwrap_or(close).saturating_add(2)..)?;
    }
    Some(rest)
}

#[cfg(test)]
mod tests {
    use super::ends_transaction;

    #[test]
    fn every_spelling_that_ends_a_transaction_is_found() {
        for sql in [
            "COMMIT",
            "commit work;",
            "END",
            "ABORT",
            "ROLLBACK",
            "ROLLBACK TRANSACTION AND CHAIN",
            "PREPARE TRANSACTION 'held'",
            ";\t\n COMMIT",
            "-- SELECT\rCOMMIT",
            "/* /* */ SELECT */ COMMIT",
            "/*/**/*/COMMIT",
        ] {
            assert!(ends_transaction(sql), "{sql:?}");
        }
    }

    #[test]
    fn statements_that_leave_it_open_are_not() {
        for sql in [
            "",
            "SELECT 'COMMIT'",
            "commit_all",
            "SAVEPOINT attempt",
            "ROLLBACK TO attempt",
            "ROLLBACK /* back */ WORK TO SAVEPOINT attempt",
            "PREPARE plan AS SELECT 1",
            "-- COMMIT",
            "/* /* */ COMMIT",
        ] {
            assert!(!ends_transaction(sql), "{sql:?}");
        }
    }
}
