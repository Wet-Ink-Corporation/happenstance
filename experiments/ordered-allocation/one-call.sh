#!/usr/bin/env bash
# The one-call append against the shipped arm. "s1" is the shipped, unsafe append
# folded into one statement: it separates the round trips saved from the
# mechanism's own cost. About 25 minutes; one-call.sh cond same runs only those.
set -euo pipefail
cd "$(dirname "$0")"
OUT=results/one-call.csv
if [ $# = 0 ]; then set -- uncond cond same; echo 'workload,clients,rep,arm,rows_per_s,latency_ms,failed,retried,conflicts' > $OUT; fi
for rep in 1 2 3; do for c in 64 8 32 1; do for w in "$@"; do
  arms='shipped z shipped'; [ $w = uncond ] && arms='shipped z shipped s1 shipped'
  ARMS=$arms bash run.sh bench $w $c $rep >> $OUT
done; done; done
echo 'arm,clients,events,lost_to_reader,bypassed_guards' > results/one-call-race.csv
for c in 8 32 64; do bash run.sh race $c z w v >> results/one-call-race.csv; done
python3 ratios.py $OUT > results/one-call-ratios.csv
