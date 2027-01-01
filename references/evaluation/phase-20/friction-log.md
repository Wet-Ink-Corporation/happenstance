# The friction log for phase 20's reader session

## Status

**No session has been run, and this file holds no findings.** Every slot still to be filled reads
`NOT-YET-RECORDED`. When the session has run, replace this paragraph with its date and the version it
used. Until then nothing here may be cited as evidence.

Written for #165. The rules come from [`session-protocol.md`](session-protocol.md), which was fixed
first. #167 fills this in, and #203 uses the same session.

## Scenario

Copied from [`session-protocol.md`](session-protocol.md), *The scenario*, which is the source:

> You are building a booking system for shared meeting rooms, where a room can't be booked twice for
> the same hour and nobody may hold more than three bookings in a day. Using the happenstance library,
> write a small Rust program that makes a booking only when both rules allow it, even if someone else
> books at the same moment.

## Session record

| Field | Value |
| --- | --- |
| Facilitator, and what they have to do with this library | `NOT-YET-RECORDED` |
| Reader: a name, or a pseudonym and who can vouch for it | `NOT-YET-RECORDED` |
| The reader's relationship to anyone who worked on the library, or `none` | `NOT-YET-RECORDED` |
| How it was run: `watched live`, or `recorded`, and who keeps the recording | `NOT-YET-RECORDED` |
| Date of the reader's answers below | `NOT-YET-RECORDED` |
| Session date | `NOT-YET-RECORDED` |
| Version walked, and the commit its tag points at | `NOT-YET-RECORDED` |
| Platform | `NOT-YET-RECORDED` |
| Rust toolchain, as `rustc -V` prints it | `NOT-YET-RECORDED` |
| Browser | `NOT-YET-RECORDED` |
| Assistive technology, or `none` | `NOT-YET-RECORDED` |
| AI assistant: the tool and the model, or `none` | `NOT-YET-RECORDED` |
| Which pages the reader read for themselves, and which only the assistant did | `NOT-YET-RECORDED` |
| Narration mode | Concurrent, from [`session-protocol.md`](session-protocol.md), *How the session runs* |
| Did the reader know dynamic consistency boundaries beforehand? | `NOT-YET-RECORDED` |
| Did the reader use the keyboard only? Either answer is fine | `NOT-YET-RECORDED` |

The reader's answers to *Who can't be the reader*, as they gave them:

| Line | Answer |
| --- | --- |
| Wrote or reviewed any part of the library, its documentation or its website | `NOT-YET-RECORDED` |
| Read source code under `crates/` | `NOT-YET-RECORDED` |
| Read anything under `.kb/`, `references/`, `runbook/`, `spec/` or `.bklg/` | `NOT-YET-RECORDED` |
| Was told how the library works by someone who worked on it | `NOT-YET-RECORDED` |
| Has used the library before | `NOT-YET-RECORDED` |
| Comfortable writing Rust, and knows what event sourcing is | `NOT-YET-RECORDED` |

**Verdict:** `NOT-YET-RECORDED`. Exactly one of `eligible`, `ineligible` or
`ineligible-but-used-anyway`. The third means the session has not met its bar, and names the line
broken. To change a verdict, write the new one under the old one with the reason.

## Severity scale

Copied from [`session-protocol.md`](session-protocol.md), *The severity scale*, which is the source.
Mark each stumble as you write it down. For a recorded session, that is the first time you watch it.

| Mark | Meaning |
| --- | --- |
| `0 not a problem` | Noted, and it cost the reader nothing |
| `1 cosmetic` | Noticed, and no time lost |
| `2 minor` | Slowed the reader, who recovered alone |
| `3 major` | Took the reader a long time, or left them with a wrong idea they later corrected |
| `4 catastrophe` | Stopped the reader, or left them with a wrong idea at the end |

## Chronological record

New entries go at the end. Ids are `FL-001`, `FL-002` and so on, in the order things happened. They
are never reused or reordered, and a heading never changes once written, because other files link to
it. Nothing already written is edited. Later changes go in that entry's *Revisions*.

Copy this for each entry, and add one blank line after it:

```text
### FL-001 — a few words on what happened

- **Time:** minutes from the start
- **Kind:** observation | reaction | intervention | abandonment
- **Severity:** a mark from the scale; `n/a` for anything that is not a stumble
- **What happened:** what the reader did: what they searched for, opened, followed and ran. Then what they said, in quotes.
- **Disposition:** not yet dispositioned
- **Revisions:** none
```

An **intervention** is any help from the facilitator. If there is no such entry, there was no help. An
**abandonment** is the reader stopping, which is a valid end and not a failed session.

After the session each stumble gets exactly one disposition, in place of `not yet dispositioned`:

- `fixed: <pull request>`
- `accepted: <the reason>`
- `routed: #<issue>`
- `escalated: DT-<n>`, for something that would reopen a settled design tension

"Noted" is not a disposition. If one changes later, leave it and add the new one under *Revisions*,
with the date and the reason.

**Entries:** `NOT-YET-RECORDED`

### The three questions

Ask these at the end, and write the answers word for word. Mark a wrong idea as an entry of its own
above.

| Question | Answer |
| --- | --- |
| Why can't two people book the last free hour at once in your program? | `NOT-YET-RECORDED` |
| Your program reads some events before it writes. What would go wrong if it read too few? | `NOT-YET-RECORDED` |
| What would you have to change if a third rule were added? | `NOT-YET-RECORDED` |

## Dispositions index

Worked out from the record above, which is the authority. Deleting this section would lose nothing.

| Looking for | It is at |
| --- | --- |
| Stumbles that were fixed | `NOT-YET-RECORDED` |
| Stumbles accepted as they are | `NOT-YET-RECORDED` |
| Stumbles routed or escalated | `NOT-YET-RECORDED` |

## Scope of the claim

Written before the session, so that it can't be fitted to the findings:

> Real stumbles were captured, and each can be traced to what was done about it. One reader used the
> documentation once. This does not show that no other stumbles exist, or how common these are.

Use that text wherever this log is summarised (#172).

## Hand-off

For the phase's closing work (#153).

| Field | Value |
| --- | --- |
| Persona directly observed | `NOT-YET-RECORDED` |
| Session date | `NOT-YET-RECORDED` |
| Version walked | `NOT-YET-RECORDED` |
| Scope | The text under *Scope of the claim* |
| Was a second session needed? `run`, or `declined` with the reason | `NOT-YET-RECORDED` |
| Log handed to, and when | `NOT-YET-RECORDED` |

Hold a second session if one defect stopped the reader early, because that defect hid everything
after it.
