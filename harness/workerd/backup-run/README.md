# A backup and a restore on a deployed Durable Object

One run, asked for in [#805](https://github.com/Wet-Ink-Corporation/happenstance/issues/805). `1.0.0` waited for it.
It passed on 2 January 2027, and the [result](../../../experiments/durable-object-limits/README.md#a-backup-and-a-restore-at-the-size-of-a-real-log)
is recorded. The workflow stays, to run it again.
The restore drill (`test/backup.test.ts`) has a small log and local `workerd`. This asks the same of the published
release candidate at the size of a real log: **does a backup and a restore fit inside a real object's CPU, memory and
request limits, and how long do other requests wait meanwhile?**

## What happens

1. It fills one object with 232,000 events, 1,000 at a time, and times 100 single saves with nothing else going on.
2. It exports the whole log twice while saves go on: once without a pause, and once with a pause of 1 ms after each
   chunk, as the [guide](../../../docs/run-on-a-durable-object.md) advises. It times every save.
3. It appends 2,000 more events and exports an incremental file.
4. It has a second object check both files, restore them, and compare itself with them.
5. It reads both objects back as text, and compares every event with its own list of what was acknowledged. That does
   not go through the library's comparison, so a fault in one does not hide in the other.

A step the platform or the network cuts short gets three attempts, and every time it happened is in the results. A
restore tried again goes on from what landed. A wrong answer, a store error or a panic ends the run. One thing looks
the same from outside: an export that fails after it began only breaks off. `worker-log.jsonl`, beside the results,
has the reason, if Cloudflare let the run read the Worker's log.

## What it costs

About 3.5 million rows written: 7 an event for the appends and 8 for the restore, both measured locally. The Workers
Paid plan includes 50 million a month, and the week-long run uses about 2.2 million. So it should add nothing to the
bill, or about $3.50 if the month's rows are used up. The object refuses an append once it is at 320,000
events, whatever the runner asks, and the restore writes only what the files hold.

## Running it

It needs this workflow on `main`.

- **Start:** Actions → Backup run → *Run workflow*. It checks that the tag holds the source crates.io serves, deploys
  a Worker named `happenstance-backup-run`, runs, and deletes the Worker and its data, whether it passed or not.
- **Look at it:** the run's summary page has the results. The artifact `backup-run-results` holds `results.md` and
  `results.jsonl`. Commit both to `experiments/durable-object-limits/results/`.
- **If the last step failed, or never ran** because GitHub lost the runner, delete the Worker `happenstance-backup-run` in Cloudflare's dashboard.

It does not touch the week-long run, which has a Worker of its own.

On local `workerd`, in about 35 seconds after the build. It needs empty objects, so give a second run another
`--persist-to`:

```console
$ npx wrangler dev --port 8787 --persist-to /tmp/backup-state --var HARNESS_TOKEN:local
$ HARNESS_TOKEN=local node backup-run/run.mjs http://127.0.0.1:8787 /tmp/backup-run
```

## What it does not show

- A file kept in object storage between the two objects. It passes through the runner.
- Times inside Cloudflare. They are seen from the runner, and the saves with nothing going on give the round trip.
- A file larger than one request may carry, 100 MB on Cloudflare's smaller plans. Its answer is a chain of smaller
  files, with `Export::stop`.

## The pieces

| File | What it is |
|---|---|
| `drill.mjs` | the steps, the second judge and the report. No I/O |
| `run.mjs` | the command line: files, the clock and `fetch` |
| `../src/object/backing_up/pieces.rs` | the object's half, in Rust: a file out and in without holding it whole |
| `../test/backup-run.test.ts` | a small run on local `workerd`, and each failure it looks for, caused on purpose |
