# Append cost: Linux 6.18.44-fc-v5796, 4 cores, ext2/ext3

| batch | arm | synchronous | median µs | mean µs | p99 µs |
| ---: | --- | ---: | ---: | ---: | ---: |
| 1 | normal | 1 | 30 | 47 | 92 |
| 1 | full | 2 | 199 | 220 | 709 |
| 10 | normal | 1 | 63 | 98 | 382 |
| 10 | full | 2 | 311 | 365 | 1009 |
| 100 | normal | 1 | 355 | 534 | 8424 |
| 100 | full | 2 | 963 | 1050 | 4374 |
