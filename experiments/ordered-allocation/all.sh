#!/usr/bin/env bash
# The whole measurement: about 45 minutes on a machine doing nothing else.
set -euo pipefail
cd "$(dirname "$0")"
echo 'workload,clients,rep,arm,rows_per_s,latency_ms,failed,retried,conflicts' > results/throughput.csv
for rep in 1 2 3; do for c in 64 8 32 1; do for w in uncond cond same; do bash run.sh bench $w $c $rep >> results/throughput.csv; done; done; done
echo 'arm,clients,events,lost_to_reader,bypassed_guards' > results/race.csv
for c in 8 64; do bash run.sh race $c >> results/race.csv; done
bash run.sh fixed > results/fixed.txt
python3 ratios.py results/throughput.csv > results/throughput-ratios.csv
