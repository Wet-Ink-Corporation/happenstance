| Case | Writers | 0.8.0, appends/s | this tree, appends/s | median ratio | range | busy, 0.8.0 / this tree |
|---|---|---|---|---|---|---|
| plain, ten events, one tag a writer | 64 | 7624 | 6485 | **0.85** | 0.72 to 0.86 | 0 / 0 |
| plain, 40 events, a tag each | 64 | 2984 | 1440 | **0.48** | 0.42 to 0.51 | 0 / 0 |
| plain, 40 events, a tag each, alone | 1 | 1345 | 1284 | **0.97** | 0.89 to 1.00 | 0 / 0 |
| plain, one tag a writer | 64 | 14038 | 13983 | **1.00** | 0.91 to 1.16 | 0 / 0 |
| plain, one tag for all | 64 | 14390 | 14413 | **1.00** | 0.92 to 1.02 | 0 / 0 |
| guarded, one tag a writer | 64 | 2093 | 9125 | **4.39** | 3.28 to 4.47 | 2783 / 0 |
| guarded, one tag for all | 64 | 2725 | 2428 | **0.89** | 0.74 to 0.92 | 2651 / 0 |
| plain, alone | 1 | 2574 | 2458 | **0.95** | 0.94 to 0.99 | 0 / 0 |
| guarded, alone | 1 | 410 | 1775 | **4.27** | 0.78 to 4.88 | 0 / 0 |

One `head`, idle: 96.67µs at 0.8.0, 111.535µs in this tree.
