"""Loses events or bypasses guards under load, or shows that it cannot.

A projection reader polls the frontier read from its checkpoint while pgbench runs
conditional and unconditional appends on ONE tag. An event the reader never
received is lost for good. check.sql then counts guards that were false."""
import subprocess, sys, threading, time
C, ARMS = sys.argv[1], sys.argv[2:] or ['shipped', 'a', 'ad']
def q(s): return subprocess.run(['psql', '-XqAt', '-c', s], capture_output=True, text=True, check=True).stdout.split()
bad = 0
for arm in ARMS:
    q("TRUNCATE event; ALTER SEQUENCE event_position_seq RESTART WITH 1;")
    b = subprocess.Popen(['pgbench', '-n', '-M', 'prepared', '-D', 'hot=1', '-c', C, '-j', '4', '-T', '8', '--max-tries=8',
                          '-f', f'bench/cond-{arm}.sql@3', '-f', f'bench/uncond-{arm}.sql@1'], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    seen = 'position <= happenstance_frontier()' if arm[0] in "vwxz" else 'xact_id < pg_snapshot_xmin(pg_current_snapshot())'
    s = subprocess.Popen(['psql', '-XqAt'], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
    cp = got = 0; last = False
    while True:
        done = b.poll() is not None
        s.stdin.write(f"SELECT count(*), coalesce(max(position), {cp}) FROM event WHERE position > {cp} AND {seen};\n"); s.stdin.flush()
        n, cp = map(int, s.stdout.readline().split('|')); got += n
        if last: break
        last = done
    err = b.stderr.read()
    if 'aborted' in err: sys.exit(err)
    rows = int(q('SELECT count(*) FROM event')[0])
    byp = int(subprocess.run(['psql', '-XqAt', '-f', 'bench/check.sql'], capture_output=True, text=True, check=True).stdout)
    print(f'{arm},{C},{rows},{rows - got},{byp}', flush=True)
