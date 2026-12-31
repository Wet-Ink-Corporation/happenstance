# Two events under one identity: who is handed the evidence, and what noticing costs

For [ADR-0124](../../.kb/decisions/0124-a-reused-identity-is-reported-not-refused.md), the second
half of #572. Not a crate in the workspace, and not a gate step.

`run.sh` does two things with SQLite stores.

**Who is told.** A device syncs `Base`, is backed up, syncs `LostTail`, and is then put back to the
backup without a re-mint. It appends `AfterRestart`, which takes `LostTail`'s position, and
`Later`. One sync runs through a peer that records what crossed the edge each way. The result shows
that nothing is reported, and that each side was offered the event that contradicts its own.

**What noticing costs.** It offers a store 10,000 events it already holds, 128 to a call, and
separately reads each held row by its origin pair and compares it. Nine rounds, medians. The
comparison runs outside the ingest and reads the tags without decoding them, so it estimates the
cost and is not an implementation. No other adapter was measured.

[`results/run.txt`](results/run.txt) is the output, on a 4-CPU Linux host.
