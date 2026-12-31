#!/usr/bin/env bash
# Runs ADR-0121's measurement on a throwaway local cluster. See README.md.
#   run.sh start | stop | bench WORKLOAD CLIENTS REP | race CLIENTS [ARM...] | fixed
set -euo pipefail
cd "$(dirname "$0")"
BIN=${PGBIN:-/usr/lib/postgresql/16/bin}
DATA=${DATA:-/var/lib/postgresql/ordered-allocation}
SECS=${SECS:-8}
export PGHOST=/tmp PGPORT=${PGPORT:-55433} PGUSER=postgres PGDATABASE=oa PGOPTIONS='-c client_min_messages=warning'
q() { psql -XqAt -v ON_ERROR_STOP=1 "$@"; }
pg() { if [ "$(id -u)" = 0 ]; then runuser -u postgres -- "$@"; else "$@"; fi; }

reset() {
  q -c "TRUNCATE event; ALTER SEQUENCE event_position_seq RESTART WITH 10001;" \
    -c "INSERT INTO event (position, event_type, data, tags, origin_store, origin_position, recorded_at, write_group)
        SELECT g, 'Seat', '-1', ARRAY['c:' || (-g % 500 - 1)]::text[], (SELECT v FROM store_meta WHERE k = 'store_id'), g, 0, g
          FROM generate_series(1, 10000) g" \
    -c "VACUUM ANALYZE event" -c "CHECKPOINT"
}

# one ARM WORKLOAD CLIENTS SECS -> "rows/s,latency_ms,failed,retried,conflicts"
one() {
  local arm=$1 w=$2 c=$3 secs=$4 hot=0 file=cond
  case $w in uncond) file=uncond ;; cond) ;; same) hot=1 ;; esac
  reset
  pgbench -n -M prepared -D hot=0 -c "$c" -j $((c < 4 ? c : 4)) -T 1 -f "bench/$file-$arm.sql" --max-tries=8 >/dev/null 2>&1
  reset
  local out; out=$(pgbench -n -M prepared -D hot=$hot -c "$c" -j $((c < 4 ? c : 4)) -T "$secs" --max-tries=8 -f "bench/$file-$arm.sql" 2>&1)
  if grep -q 'aborted' <<<"$out"; then echo "$out" >&2; exit 1; fi
  local rows; rows=$(q -c "SELECT count(*) - 10000 FROM event")
  local get; get() { sed -nE "s/^$1: ?=? ?([0-9.]+).*/\1/p" <<<"$out" | head -1; }
  local done_; done_=$(get 'number of transactions actually processed')
  echo "$(awk "BEGIN{printf \"%.0f\", $rows/$secs}"),$(sed -nE 's/^latency average = ([0-9.]+).*/\1/p' <<<"$out"),$(get 'number of failed transactions'),$(get 'number of transactions retried'),$((done_ - rows))"
}

case $1 in
start)
  pg mkdir -p "$DATA"; pg "$BIN/initdb" -D "$DATA" -A trust -U postgres >/dev/null
  pg "$BIN/pg_ctl" -D "$DATA" -w -l "$DATA/log" -o "-p $PGPORT -k /tmp -c listen_addresses='' -c max_connections=200 -c shared_buffers=1GB -c max_wal_size=8GB" start >/dev/null
  PGDATABASE=postgres q -c "CREATE DATABASE oa"
  for f in ../../crates/happenstance-postgres/migrations/*.sql sql/*.sql; do q -1 -f "$f"; done
  q -c "INSERT INTO store_meta (k, v) VALUES ('store_id', decode(repeat('ab', 16), 'hex')) ON CONFLICT DO NOTHING"
  { q -c "SELECT version()"; q -c "SELECT name, setting FROM pg_settings WHERE name IN ('fsync','synchronous_commit','shared_buffers','max_wal_size','full_page_writes')"; nproc; } | tee results/environment.txt ;;
stop) pg "$BIN/pg_ctl" -D "$DATA" -m fast stop; rm -rf "$DATA" ;;
bench) # paired: the shipped arm before, between and after
  for arm in ${ARMS:-shipped a shipped ad shipped}; do echo "$2,$3,$4,$arm,$(one "$arm" "$2" "$3" "$SECS")"; done ;;
race) shift; python3 race.py "$@" ;;
fixed) python3 fixed.py ;;
esac
