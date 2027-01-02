# A week on one deployed Durable Object

The run `1.0.0` waits for ([#559](https://github.com/Wet-Ink-Corporation/happenstance/issues/559),
[ADR-0133](../../../.kb/decisions/0133-1-0-0-waits-for-a-week-on-a-deployed-object.md)).
It asks one question of the published release candidate: **on a real Cloudflare object, over a week of writes,
redeployments and idle hours, is every acknowledged event still there once, in order?**

## What happens

About once an hour a GitHub job runs one round, and then a second job waits and starts the next. GitHub's own schedule
only starts a round again if that chain breaks, because it runs hours late here:

1. It asks the object for its newest event, and times that request. The object has usually been evicted by then.
2. It reads the whole log and compares every event with the ledger of what was acknowledged.
3. It appends until the log is as long as it should be by now, about 1,850 events an hour. Batches hold 1 to 1,000
   events. Some have no guard. Some have a guard that must pass, and some one that must refuse. Some are two appends
   sent together behind one guard, of which exactly one may land.
4. It reads and compares everything again, then times a read of the whole log and of one tag, and compares how many
   events each of those found.

Twice a day a round also deploys the same code again in the middle of step 3, which resets the object under a write.
In the fourth day there are twelve hours with no request at all.

An append whose answer never came is **in doubt**: it may be in the log or not, but never in part, and never behind a
guard that should have refused it. Once a read has returned it, it may not disappear. It is counted, and it is not a
failure. Eleven in a row while reads still work is one.

A GitHub runner can be lost with the ledger it holds, so each round first stores that it begins. The round after a
lost one takes over the batches it finds from then on, if they are exactly what that round would have sent, and the
report says how many. Where their guards stood is lost, so for those it checks only that no stale guard let one in and
that no race was won twice.

## What it costs

| | Most it can use | In the Workers Paid plan |
|---|---|---|
| Rows written | about 2.2 million, at the 7.1 an event measured locally | 50 million a month |
| Rows read | about 300 million | 25 billion a month |

So it should add nothing to the bill. Two limits on rows **written** hold if that is wrong, and nothing limits rows
read except the number of rounds:

- the runner stops for good before it could write 10 million rows, and charges an append in doubt at its worst case;
- the object refuses to grow past 320,000 events, whatever the runner asks. That holds even if the ledger is lost.

## Running it

It needs `1.0.0-rc.1` on crates.io, and this workflow on `main`.

- **Start:** Actions → Soak → *Run workflow* → `start`. It checks that the tag holds the source crates.io serves,
  deploys a Worker named `happenstance-soak`, and begins. Each round then starts the next. The other choice, `round`,
  only carries on a run that was started.
- **Look at it:** each round's summary page shows the results so far.
- **Stop early:** *Run workflow* → `stop`. It deletes the Worker and its data too. Look that the job ran: GitHub
  keeps only one job waiting, so an hourly round that arrives behind it cancels it.
- **Leave the secret `CLOUDFLARE_API_TOKEN` alone during the week.** The Worker's own token is made from it, so a new
  one locks the runner out and the run has to start again.

After seven days the next round checks the log once more and writes the results. The run is **finished** if the week
did what it was for: the events, rounds, redeployments, resets and idle hours that `least` in `ledger.mjs` asks for,
and few appends in doubt, of every size and every kind of guard. Then it deletes the Worker. The artifact
`soak-ledger` of that run holds `results.md` and the ledger. Commit both to
`experiments/durable-object-limits/results/`, within 90 days, and then remove the `schedule` from
`.github/workflows/soak.yml`.

**If a check fails, a limit is reached, or the week was inconclusive**, the job turns red, no further round runs, and
the Worker is left alone, because it is the evidence. Run `delete` once somebody has looked. `1.0.0` still waits.

**If the object can't be reached**, the job turns red and the next round carries on.

## What it does not show

- More than one object, or a load near an object's limits.
- A restore from a bookmark, which `deployed-remint.mjs` covers.
- Times inside Cloudflare. They are measured from a GitHub runner, and the report gives the round trip beside them.

## The pieces

| File | What it is |
|---|---|
| `ledger.mjs` | the agreed limits, the plan of batches, the ledger, the judge and the report. No I/O |
| `round.mjs` | one round, over whatever sends its requests |
| `run.mjs` | the command line: files, the clock and `fetch` |
| `published.sh` | compares a tag's source with crates.io's |
| `../src/soak.rs` | the object's half, in Rust: append, read a page, count |
| `../test/soak.test.ts` | a short week on local `workerd`, and each failure the judge names, caused on purpose |
