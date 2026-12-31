//! The example is run, and its claims are read off what it printed.
//!
//! The tests live in `mod runs` because `xtask/src/proof.rs` matches
//! fully-qualified test names.

#[cfg(test)]
mod runs {
    use std::process::Command;

    /// Runs the example and returns everything it printed.
    fn transcript() -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_erasing-a-customer"))
            .output()
            .expect("the example binary should be runnable");

        assert!(
            output.status.success(),
            "the example exited with {}\n--- stdout ---\n{}\n--- stderr ---\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );

        String::from_utf8(output.stdout).expect("the transcript should be UTF-8")
    }

    /// What was printed under `heading`, up to the next heading.
    fn section<'a>(transcript: &'a str, heading: &str) -> &'a str {
        let (_, after) = transcript
            .split_once(&format!("== {heading} ==\n"))
            .unwrap_or_else(|| panic!("no section `{heading}`\n{transcript}"));
        after.split("\n== ").next().unwrap_or(after)
    }

    /// The name is in the view before the request and in no view after it,
    /// while the orders still count.
    #[test]
    fn one_customer_is_erased_and_the_log_still_replays() {
        let transcript = transcript();
        let before = "c-1  Ada Lovelace <ada@example.com>  2 orders  200\n";
        let after = "c-1  (erased)  2 orders  200\n";
        let other = "c-2  Grace Hopper <grace@example.com>  1 orders  45\n";

        let first = section(&transcript, "the view, before");
        assert!(
            first.contains(before) && first.contains(other),
            "{transcript}"
        );

        // Read off the request in the log, and safe to run again.
        assert_eq!(
            section(&transcript, "c-1 asks to be forgotten"),
            "   keys destroyed: 1\n   keys destroyed by running it again: 0\n",
            "{transcript}"
        );

        for heading in [
            "the view, caught up after the erasure",
            "a new view, replayed from the first event",
            "a new view, replayed from the old backup",
        ] {
            let view = section(&transcript, heading);
            assert!(
                view.contains(after) && view.contains(other) && !view.contains("Ada"),
                "`{heading}` is wrong\n{transcript}"
            );
        }

        assert!(
            section(&transcript, "a decision after the erasure")
                .contains("refused: customer c-1 was erased"),
            "{transcript}"
        );
    }

    /// A key nobody recorded destroying stops the view and is not read as an
    /// erasure, which would blank a customer because of a broken key store.
    #[test]
    fn a_lost_key_stops_the_view() {
        let transcript = transcript();

        assert!(
            section(&transcript, "a lost key is not an erasure")
                .contains("no key for customer c-1, and no record that it was destroyed"),
            "{transcript}"
        );
    }
}
