# The walker's sheet

For the person doing the walks. This is the only file to read beforehand. Don't open the one beside
it, `checker-sheet.md`: it says where each walk should end, and a walk that knows its destination
shows nothing.

You are checking whether the documentation can be followed from where a developer starts. Nobody is
testing you. **A walk that gets stuck is as useful as one that arrives**, so stop when you would
really have given up, and write down where.

## Before you start

Write down, before the first step:

- your name, and what you have to do with this library;
- whether you wrote any of its documentation or code, and what you already know of it;
- the date, your platform, `rustc -V`, your browser, and any assistive technology, or "none";
- the version you are given to walk.

Four rules for all of them:

1. **Keyboard only.** Don't touch the mouse or trackpad. Write down the keys you used at every step,
   such as `Tab` and `Enter`, `Ctrl+F`, or `/` for the search on docs.rs.
2. **Find each page yourself,** and not through an AI assistant. These walks check that one page leads to
   the next.
3. **Don't look at the library's repository**, its issues or its records, and don't ask anyone who
   worked on it.
4. **Write each step as you take it**, not at the end: where you were, what you used, the keys, and
   where you landed. Keep the failed ones. If you already know something that helps, say so there.

## Walk 1 — from the front door

You have twenty minutes to decide whether to use this library. You have just run
`cargo add happenstance`, and all you have is its name. Open its page on crates.io, and its page on
docs.rs.

1. On each page, before you scroll: are you offered anything that teaches the library, and where on
   the screen is it? Copy the sentence. Are the two the same?
2. Starting from crates.io, follow whatever you would follow until you reach a passage that teaches
   you something. Write down its page and heading, what the page says it answers, and whether it says
   what to read first.
3. How many minutes did it take, and how many pages did you open?

## Walks 2 and 3 — a second question

Carry on from walk 1, as the same reader. Read on through the guide until you have finished its page
called *Your first encounter*. Then write down, in your own words, what you would now ask.

Follow each of these two questions to its answer. They are two plausible questions, so they may not be
yours:

- **Walk 2:** "Is 'dynamic' just a polite word for unstructured — where is the structure?"
- **Walk 3:** "Is DCB a modelling technique or a routing technique?"

For each, start again from *Your first encounter* and write down:

1. every step, and the heading you landed on;
2. the sentence that answers the question, copied;
3. whether that page tells you what it assumes you have read;
4. if it did not answer you, whether it says where to go next.

## Walk 4 — from a compiler error

You are writing a storage adapter. In a new directory run `cargo new --lib two-flavours`, add
`happenstance-core` at the version you were given, and put this in `src/lib.rs`:

```text
use happenstance_core::{EventStore, MemoryEventStore, Query, ReadOptions, SendEventStore};

pub fn read_everything(store: &MemoryEventStore) {
    let _events = store.read(&Query::all(), ReadOptions::new());
}
```

Run `cargo build` and keep the whole error. Use `rustc` 1.97.1 if you can, because the wording of the
error changes between versions.

All you have now is that message and the file that defines `EventStore`. Open it on docs.rs through
its *source* link, or in your editor with "go to definition". You may search for anything the message
says.

1. Before you follow any link: does that file tell you which call is ambiguous, and how to fix it? Copy
   the sentence.
2. You also want to know *why* the library is built this way. Follow what the file offers, and write
   down where you land: the page, the heading, and what the page says it answers.
