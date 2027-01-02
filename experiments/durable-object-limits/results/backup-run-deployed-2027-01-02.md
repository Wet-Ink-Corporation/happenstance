# A backup and a restore on a deployed Durable Object

**Passed.**

Library: v1.0.0-rc.1. Harness: 844c869920ddcb762802867d0bf9f3f436bd6dd5. Began 2027-01-02T04:10:17.095Z.

Every time is seen from the machine that ran this, so it includes the network.

| Step | Time | Events in the log | File | Saves while it ran |
|---|---|---|---|---|
| filled | 33.7 s | 232000 |  |  |
| idle saves |  |  |  | 100 saves: median 60 ms, p95 71 ms, longest 84 ms |
| full export, no pause | 5.0 s | 232100 | 40.5 MB | 21 saves: median 215 ms, p95 295 ms, longest 316 ms |
| full export, paused | 5.2 s | 232121 | 40.5 MB | 43 saves: median 97 ms, p95 154 ms, longest 180 ms |
| incremental export | 0.2 s | 234164 | 0.4 MB |  |
| checked | 3.4 s |  | 40.9 MB |  |
| restored | 21.7 s | 234164 |  |  |
| compared | 13.6 s |  |  |  |
| read live back | 10.9 s | 234164 |  |  |
| read restored back | 13.2 s | 234164 |  |  |

Cut short by the platform or the network, 1 times. Each step gets 3 attempts:
- the restore, attempt 1: restored backup/restore?checked: [500] Durable Object exceeded its CPU time limit and was reset.
