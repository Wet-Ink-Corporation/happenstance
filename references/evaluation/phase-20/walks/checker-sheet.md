# The checker's sheet, for the walk

**Walkers: close this file.** It gives the answers away.

Prepared 2027-01-01 for #194. **No walk by a person has been done.** These sheets only mean that one
can now be.

## One walk by a person, and three by a test

The plan asked a person for four walks. On 2027-01-01 the owner ruled that a person is not needed to
confirm that links work, and kept only the first, which asks whether somebody *notices* the way in.
This replaces the human walks that #191 and #197 asked for.

On 2027-01-02 the owner also loosened the first walk. The plan asked for it by keyboard only, with every
key written down. The walker now explores as they like, uses only the keyboard for part of the time, and
gives an opinion. What that loses is a record that the whole path was walked by keyboard.

| The plan's walk | Issue | Who does it now |
| --- | --- | --- |
| From the front page to the guide | #194 | A person, with [`walker-sheet.md`](walker-sheet.md) |
| "Is 'dynamic' just a polite word for unstructured?" | #197 | `xtask/tests/reader_routes.rs` |
| "Is DCB a modelling technique or a routing technique?" | #197 | The same |
| From the `E0034` compiler error to the reason for it | #191 | The same |

**What the test holds**, in every run of the gate: the section a reader is in when the question comes up
still has a link to the heading that answers it, and both front pages make the same offer of the guide
before their first heading or program. It reads the source files. It does not open a browser, and it can't
say whether the answer satisfies anybody, or whether a reader would think to follow the link. The outside
reader's session ([`session-protocol.md`](../session-protocol.md)) is where that shows.

**One run in a real browser**, on 2027-01-01, by the same AI session that wrote the test. In Chromium, on
the site built from commit `52dfa9a6`, each link for #197 was reached with `Tab` alone from the top of
*Your first encounter*: 48 and 49 presses. Each had a visible focus outline and was on screen. The links
name the published site, so the script opened the same address on the local copy instead of pressing
`Enter`, and each landed on its heading. The link for #191 was not tried in a browser.

## Who can walk

Somebody who did not write the pages, which rules out Ryan, whose name is on the commits, and any
session of an AI that wrote them. They must not have used the guide. They don't have to be a programmer,
because the walk is about finding a page, and the record says so if they are not.

**Not the outside reader before their session.** Walking first would spend the fresh eyes that the session
needs, and afterwards they know the guide.

Give them [`walker-sheet.md`](walker-sheet.md) as a copy, and the version to use: `1.0.0-rc.1`, or a later
candidate. crates.io and docs.rs may open on the newest stable release instead, so give them the two
addresses with the version in them.

## Where the walk should end

On a page of the guide, within twenty minutes. Each front page offers "Guide-level documentation", on
docs.rs without scrolling.

It counts as stuck if they gave up, ran out of time, or never reached the guide. An offer that they found
hard to spot is a finding even when they arrived. The walker isn't asked whether the two pages make the
same offer, because the test holds that.

## Writing the record

One file beside this one, `walk-1-front-door.md`. Headings in this order, so that a reader knows the terms
before the result:

1. **The walk:** its date, not the commit's; the version and the commit its tag points at; platform,
   browser and assistive technology.
2. **The walker:** their name, one sentence on what they did and did not write, and what they knew.
3. **What they had at the start, and what they could not use.** Anything that leaked goes here.
4. **What happened:** one table of the routes they tried, with what they used, mouse or keyboard, and
   where each led. Leave a cell empty where their notes say nothing.
5. **Where they landed:** the page that first explained the library to them, and how long it took.
6. **The result:** `arrived` or `stuck`, and then their opinion, of the whole and of the keyboard part.
7. **What this shows:** *This is evidence that the path exists for somebody who did not write it. It is
   not evidence that a stranger finds it.*

Copy their words. Don't tidy a failed route away.

**If the walk got stuck, the record is still finished.** Commit it as it is, file an issue for what
stopped them, and don't fix the page in the same pull request. A later walk is a new dated entry in the
same file, under the first, and the first is never edited.

The pull request for the record closes #194.
