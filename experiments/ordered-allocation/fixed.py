"""The interleavings ADR-0121 argues about, one at a time, on real sessions."""
import subprocess, os, time, sys, threading, queue

class S:
    """One psql session. `run` waits for the statement; `send` does not."""
    def __init__(s):
        s.p = subprocess.Popen(['psql', '-XqAt'], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                               stderr=subprocess.STDOUT, text=True, bufsize=1)
        s.q = queue.Queue()
        threading.Thread(target=lambda: [s.q.put(l.rstrip('\n')) for l in s.p.stdout], daemon=True).start()
    def send(s, sql): s.p.stdin.write(sql + '\n\\echo @@\n'); s.p.stdin.flush()
    def wait(s, t=15):
        out = []
        while (l := s.q.get(timeout=t)) != '@@': out.append(l)
        return out
    def run(s, sql): s.send(sql); return s.wait()
    def blocked(s, t=1.0):
        try: l = s.q.get(timeout=t)
        except queue.Empty: return True
        s.q.queue.appendleft(l); return False

INS = """INSERT INTO event (position, event_type, data, tags, origin_store, origin_position, recorded_at, write_group)
 VALUES ({p}, 'Seat', '-1', ARRAY['{t}'], '\\x{o}', {p}, 0, {p});""".replace('{o}', 'ab' * 16)
GUARD = "SELECT coalesce(max(position),0) FROM event WHERE event_type IN ('Seat') AND tags @> ARRAY['{t}'] AND position > 0;"
LOCKS = "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory';"
FRONT = "SELECT position FROM event WHERE xact_id < pg_snapshot_xmin(pg_current_snapshot()) ORDER BY 1;"
bad = 0
def check(name, ok, detail=''):
    global bad; bad += not ok
    print(('ok    ' if ok else 'FAIL  ') + name + (f'  [{detail}]' if detail != '' else ''), flush=True)
live = []
def fresh():
    while live: live[-1].p.kill(); live.pop().p.wait()
    a, b, c = live[:] = S(), S(), S()
    c.run("TRUNCATE event; ALTER SEQUENCE event_position_seq RESTART WITH 1; SELECT nextval('event_position_seq');")
    return a, b, c

# 1. Position order against xid order, on a sequence that already has a page of WAL cover.
for arm in ('shipped', 'a'):
    draw = "SELECT nextval('event_position_seq');" if arm == 'shipped' else "SELECT (happenstance_allocate(1))[1];"
    a, b, c = fresh()
    a.run('BEGIN;'); pa = a.run(draw)[0]
    b.run('BEGIN;'); pb = b.run(draw)[0]
    b.run(INS.format(p=pb, t='x')); b.run('COMMIT;')
    first = c.run(FRONT)
    a.run(INS.format(p=pa, t='x')); a.run('COMMIT;')
    second = c.run(FRONT)
    lost = bool(first) and int(second[0]) < int(first[-1])
    check(f'{arm}: reader {"loses" if arm == "shipped" else "cannot lose"} the lower position', lost == (arm == 'shipped'), f'{first} then {second}')

LK = "SELECT happenstance_lock({g}, ARRAY['type:Seat','tag:{t}']);"
def guard(s, t): s.run('BEGIN;'); s.run(LK.format(g=f"ARRAY['tag:{t}']", t=t)); return s.run(GUARD.format(t=t))[0]
def write(s, t): s.run(INS.format(p=s.run('SELECT (happenstance_allocate(1))[1];')[0], t=t)); s.run('COMMIT;')

# 2. Unconditional write against a held guard.
a, b, c = fresh()
g = guard(a, 'x'); b.run('BEGIN;'); b.send(LK.format(g='ARRAY[]::text[]', t='x'))
held = b.blocked(); write(a, 'x'); b.wait(); write(b, 'x')
check('A + D: an unconditional write waits for the guard it would falsify', g == '0' and held)

# 3. The guard that arrives second reads what the first writer committed.
a, b, c = fresh()
a.run('BEGIN;'); a.run(LK.format(g='ARRAY[]::text[]', t='x'))
b.run('BEGIN;'); b.send(LK.format(g="ARRAY['tag:x']", t='x'))
held = b.blocked(); write(a, 'x'); b.wait(); seen = b.run(GUARD.format(t='x'))[0]; b.run('ROLLBACK;')
check('A + D: a guard that waited sees the write it waited for', held and seen != '0', seen)

# 4. One-directional overlap: T1 guards x and writes y, T2 guards y and writes y.
a, b, c = fresh()
a.run('BEGIN;'); a.run("SELECT happenstance_lock(ARRAY['tag:x'], ARRAY['type:Seat','tag:y']);"); a.run(GUARD.format(t='x'))
b.run('BEGIN;'); b.send("SELECT happenstance_lock(ARRAY['tag:y'], ARRAY['type:Seat','tag:y']);")
held = b.blocked(); write(a, 'y'); b.wait(); seen = b.run(GUARD.format(t='y'))[0]; b.run('ROLLBACK;')
check('A + D: a one-way overlap is refused', held and seen != '0', seen)

# 5. Different tags do not wait for each other.
a, b, c = fresh()
guard(a, 'x'); b.run('BEGIN;'); b.send(LK.format(g="ARRAY['tag:y']", t='y')); free = not b.blocked()
b.wait(); check('A + D: disjoint guards do not wait', free)

# 6. The allocation lock is released however the call ends.
a, b, c = fresh()
check('allocate refuses a transaction that holds an xid',
      any('already holds' in l for l in (a.run('BEGIN; SELECT pg_current_xact_id();'), a.run('SELECT happenstance_allocate(1);'))[1])); a.run('ROLLBACK;')
check('no lock left after the refusal', c.run(LOCKS) == ['0'])
c.run('ALTER SEQUENCE event_position_seq MAXVALUE 5;')
e = a.run('SELECT happenstance_allocate(50);'); check('no lock left after an error inside', c.run(LOCKS) == ['0'], e[0])
c.run('ALTER SEQUENCE event_position_seq NO MAXVALUE;')
a.run("SET statement_timeout = '50ms';"); e = a.run('SELECT happenstance_allocate(50000000);')
check('no lock left after a cancel inside', c.run(LOCKS) == ['0'], e[0]); a.run('RESET statement_timeout;')
b.run("BEGIN; SELECT pg_advisory_lock(hashtextextended('happenstance:allocate', 0));")
a.run("SET lock_timeout = '100ms';"); e = a.run('SELECT happenstance_allocate(1);')
check('lock_timeout covers the wait for the allocation lock', 'lock timeout' in e[0], e[0])
b.run("SELECT pg_advisory_unlock(hashtextextended('happenstance:allocate', 0));")

# 7. The lock-free ordering (sql/alternatives.sql) and the one-call append (sql/one-call.sql).
XF = 'SELECT coalesce(max(position), 0) FROM event WHERE position <= happenstance_frontier();'
def app(t, g=False, w=None): return ("SELECT coalesce(happenstance_append(%s, ARRAY['type=Seat','tag=%s'], %s, 0, 'Seat', '-1', ARRAY['%s'])::text, 'refused');"
    % (f"ARRAY['tag={t}']" if g else "ARRAY[]::text[]", w or t, f"'tags @> ARRAY[''{t}'']'" if g else 'NULL', w or t))
a, b, c = fresh()
a.run('BEGIN;'); pa = a.run('SELECT (happenstance_draw(1))[1];')[0]
pb = b.run(app('x'))[0]; first = c.run(XF)
a.run('SAVEPOINT s;'); a.run(INS.format(p=pa, t='x')); a.run('COMMIT;')
check('x: a writer paused between its draw and its insert holds the reader back', first == ['0'] and c.run(XF) == [pb], f'{first} then {pb}')
a.run('BEGIN;'); a.run('SELECT happenstance_draw(1);'); a.run('ROLLBACK;'); pb = b.run(app('x'))[0]
check('x: an abandoned draw is a gap, not a stall', c.run(XF) == [pb])
c.run('VACUUM (FREEZE) event;'); check('x: frozen rows stay readable', c.run(XF) == [pb])
a.run('BEGIN;'); p1, p2 = a.run(app('x'))[0], a.run(app('x'))[0]; held = c.run(XF); a.run('COMMIT;')
check('x: one transaction may append twice', held == [pb] and c.run(XF) == [p2] and p1 != p2)
a, b, c = fresh()
a.run('BEGIN;'); a.run(app('x', True)); b.send(app('x')); held = b.blocked(); a.run('COMMIT;'); b.wait()
check('one call: an unconditional write waits for the guard it would falsify', held)
a, b, c = fresh()
a.run('BEGIN;'); a.run(app('x')); b.send(app('x', True)); held = b.blocked(); a.run('COMMIT;'); r = b.wait()
check('one call: a guard that waited sees the write it waited for', held and r == ['refused'], r)
a, b, c = fresh()
a.run('BEGIN;'); a.run(app('x', True, 'y')); b.send(app('y', True)); held = b.blocked(); a.run('COMMIT;'); r = b.wait()
check('one call: a one-way overlap is refused', held and r == ['refused'], r)
a, b, c = fresh()
a.run('BEGIN;'); a.run(app('x', True)); b.send(app('y', True)); free = not b.blocked(); b.wait(); a.run('COMMIT;')
check('one call: disjoint guards do not wait', free)
a.run('BEGIN ISOLATION LEVEL REPEATABLE READ;'); r = a.run(app('x')); a.run('ROLLBACK;')
check('one call: refuses a snapshot that could be older than its lock', 'READ COMMITTED' in r[0], r[0])
# 8. The ingest path updates rows it has just written (write_group::stamp). An UPDATE
# outside a subtransaction restamps xmin with the transaction's FIRST xid, taken before the draw.
for wrapped in (False, True):
    a, b, c = fresh()
    b.run('BEGIN;'); b.run('SELECT pg_current_xact_id();')
    a.run('BEGIN;'); pa = a.run('SELECT (happenstance_draw(1))[1];')[0]
    pb = b.run(app('x'))[0]
    if wrapped: b.run('SAVEPOINT s;')
    b.run(f"UPDATE event SET write_group = {pb} WHERE position = {pb};"); b.run('COMMIT;')
    first = c.run(XF); a.run('SAVEPOINT s;'); a.run(INS.format(p=pa, t='x')); a.run('COMMIT;')
    lost = int(first[0]) > int(pa)
    check('x: an UPDATE in a subtransaction keeps the fence' if wrapped else 'x: a bare UPDATE of a new row breaks the fence, so it is forbidden',
          lost != wrapped, f'{first} while {pa} was in flight')
sys.exit(bad)
