# `happenstance-neon`, against `0.8.0`

| Case | Writers | 0.8.0, appends/s | this tree, appends/s | median ratio | range |
|---|---|---|---|---|---|
| plain, one tag a writer | 64 | 8029 | 7872 | **0.98** | 0.96 to 1.01 |
| plain, ten events, one tag a writer | 64 | 3732 | 3463 | **0.96** | 0.92 to 1.02 |
| plain, one tag for all | 64 | 7627 | 7300 | **0.96** | 0.85 to 1.06 |
| guarded, one tag a writer | 64 | 236 | 4997 | **20.98** | 17.96 to 22.51 |
| guarded, one tag for all | 64 | 220 | 604 | **2.71** | 2.70 to 3.27 |
| plain, alone | 1 | 1475 | 1638 | **1.10** | 1.07 to 1.21 |
| guarded, alone | 1 | 772 | 1108 | **1.31** | 1.17 to 1.70 |

The rates are medians of each column, so they do not divide to the ratio exactly.

## How it was taken

The statements only, and no HTTP. A scratch test gave each release a transport that
wrote down the request `append` sent, and those were replayed with `pgbench` (`-M
simple`, two threads) on the server and machine the README describes. A request of
several statements ran as one transaction at the isolation level it asked for, with
the eight attempts `0.8.0` makes on a serialisation failure. Five pairs a case, one
second a run, alternating which release goes first, and a new schema a case.

So these compare what the server does. The endpoint's own time is the same for both
releases, one round trip an append, and it would pull every ratio towards 1. A
guarded append that was retried cost `0.8.0` a round trip each time, which these do
not count.

Not measured: a real Neon endpoint, and the 40-tag batch. That batch takes the same
locks through the same functions as on Postgres, so expect the same half.
