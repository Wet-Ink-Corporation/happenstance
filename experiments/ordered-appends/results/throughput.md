| Case | Writers | 0.8.0, appends/s | this tree, appends/s | median ratio | range | busy, 0.8.0 / this tree |
|---|---|---|---|---|---|---|
| plain, one tag a writer | 64 | 14205 | 15073 | **1.05** | 0.98 to 1.08 | 0 / 0 |
| plain, one tag for all | 64 | 13832 | 13592 | **1.01** | 0.93 to 1.16 | 0 / 0 |
| guarded, one tag a writer | 64 | 2264 | 7904 | **3.89** | 3.10 to 4.56 | 3309 / 0 |
| guarded, one tag for all | 64 | 2630 | 2152 | **0.86** | 0.49 to 0.95 | 2825 / 0 |
| plain, alone | 1 | 2596 | 2622 | **1.01** | 0.99 to 1.02 | 0 / 0 |
| guarded, alone | 1 | 2226 | 1860 | **0.83** | 0.72 to 0.85 | 0 / 0 |

One `head`, idle: 92.832µs at 0.8.0, 105.204µs in this tree.
