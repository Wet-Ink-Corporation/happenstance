#!/usr/bin/env bash
# The two cheaper allocations in sql/alternatives.sql, paired with the shipped
# arm like all.sh. About 20 minutes.
set -euo pipefail
cd "$(dirname "$0")"
export ARMS='shipped xd shipped nd shipped'
OUT=results/alternatives.csv
echo 'workload,clients,rep,arm,rows_per_s,latency_ms,failed,retried,conflicts' > $OUT
for rep in 1 2 3; do for c in 64 32 8 1; do bash run.sh bench uncond $c $rep >> $OUT; done; done
for c in 64 32 8 1; do for w in cond same; do bash run.sh bench $w $c 1 >> $OUT; done; done
echo 'arm,clients,events,lost_to_reader,bypassed_guards' > results/alternatives-race.csv
for c in 8 32 64; do bash run.sh race $c x xd >> results/alternatives-race.csv; done
python3 ratios.py results/alternatives.csv > results/alternatives-ratios.csv
