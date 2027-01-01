# The checker's sheet, for the keyboard-only walks

**Walkers: close this file.** It gives the answers away.

Prepared 2027-01-01 for #191, #194 and #197. **No walk has been done.** These sheets only mean that a
person can now do them.

## Who can walk

Somebody who did not write the pages, which rules out Ryan, whose name is on the commits, and any
session of an AI that wrote them. They don't have to be an outsider. That is asked only of the reader in
[`session-protocol.md`](../session-protocol.md).

- **Not the outside reader before their session.** Walking first would spend the fresh eyes that the
  session needs.
- **The outside reader after their session** can do walks 2, 3 and 4, if the record says what they had
  already seen. Walk 1 needs somebody who has not used the guide.
- One person can do all four, in order.
- **Somebody who doesn't write Rust** can do walks 1 to 3, which are about finding a page. The record
  says so, because not following what a page says is then no fault of the page. Walk 4 needs somebody who
  can build a Rust crate and read its error.

Give them [`walker-sheet.md`](walker-sheet.md) as a copy, and the version to use: `1.0.0-rc.1` once it
is published, and until then the newest release. `cargo add happenstance-core@1.0.0-rc.1` names a
candidate.

There was one earlier walk of the compiler error, on 2026-08-20, by a model of the family that wrote
the pages. Its own record says that the separation is weak, and #191 asks for a person.

## Where each walk should end

| Walk | Issue | Should end at | Counts as stuck |
| --- | --- | --- | --- |
| 1 | #194 | A named heading in the guide, within twenty minutes. Each front page offers "Guide-level documentation", on docs.rs without scrolling | The offer is below the first screen, missing from one page or different between the two, or the walk ends at the top of a page |
| 2 | #197 | *Tag, query, fold, guard*, on *Carry your invariant across*, in one link from the end of *Your first encounter* | Two links, a search, an index page, or only "that page" |
| 3 | #197 | *Where your streams went*, on the same page, in one link from the same place | The same |
| 4 | #191 | *What to read before you write an adapter*, in one link from the section *Import one flavour, not both* | Two links, or a page found only by searching the web |

For walk 4, the file alone should have unblocked them, before any link. That answer comes first in the
record.

Walk 2 and 3's starting page was not handed to them as an address: they should have reached it by
reading on. If they opened it directly, the walk does not count.

## Writing the record

One file a walk, beside this one: `walk-1-front-door.md`, `walk-2-structure.md`,
`walk-3-modelling-or-routing.md` and `walk-4-compiler-error.md`. Headings in this order, so that a
reader knows the terms before the result:

1. **The walk:** its date, not the commit's; the version and the commit its tag points at; platform,
   toolchain, browser and assistive technology.
2. **The walker:** their name, one sentence on what they did and did not write, and what they knew.
3. **What they had at the start, and what they could not use.** Anything that leaked goes here.
4. **What happened:** one table of steps, with no empty cell. The columns are step, from, what they
   used, keys, and where they landed.
5. **Where they landed:** the copied sentence, what the page assumes, and where it sends a reader
   next. For walk 4, the whole compiler error and the program as well.
6. **The result:** `arrived` or `stuck`.
7. **What this shows:** *This is evidence that the path exists for somebody who did not write it. It is
   not evidence that a stranger finds it.*

Copy their words. Don't tidy a failed step away.

**If a walk got stuck, the record is still finished.** Commit it as it is, file an issue for what
stopped them, and don't fix the page in the same pull request. A later walk is a new dated entry in the
same file, under the first, and the first is never edited.

The pull request for walk 1 closes #194, for walks 2 and 3 #197, and for walk 4 #191.
