-- Two ways to make allocation cheaper than sql/proposed.sql's, measured only
-- because that one missed ADR-0121's threshold.

-- "n": the same critical section with no exception block, so no subtransaction.
-- An error or cancel inside it LEAKS the session lock: a lower bound on what the
-- lock itself costs, not a candidate.
CREATE FUNCTION happenstance_allocate_bare(n int) RETURNS bigint[]
LANGUAGE plpgsql VOLATILE AS $$
DECLARE k CONSTANT bigint := hashtextextended('happenstance:allocate', 0); drawn bigint[];
BEGIN
    PERFORM pg_advisory_lock(k);
    PERFORM pg_current_xact_id();
    SELECT array_agg(nextval('event_position_seq')) INTO drawn FROM generate_series(1, n);
    PERFORM pg_advisory_unlock(k);
    RETURN drawn;
END $$;

-- "x": no lock. A writer takes its xid BEFORE it draws, and inserts under a
-- SECOND xid (a subtransaction's) taken AFTER it draws, which Postgres records as
-- the row's xmin. If row p's xmin is below the oldest running xid, then so is the
-- first xid of every writer that drew below p, because each took it before its own
-- draw, which came before p's. Those writers have finished, so everything at or
-- below p that will ever exist is already visible. The reader's frontier is the
-- highest such p, and it reads every row up to it.
CREATE FUNCTION happenstance_draw(n int) RETURNS bigint[]
LANGUAGE plpgsql VOLATILE AS $$
DECLARE drawn bigint[];
BEGIN
    PERFORM pg_current_xact_id();
    SELECT array_agg(nextval('event_position_seq')) INTO drawn FROM generate_series(1, n);
    RETURN drawn;
END $$;

-- STABLE is load-bearing: the frontier must come from the SAME snapshot as the read
-- that uses it. xmin is 32 bits. age() is relative to the reader's own next xid, so comparing
-- ages compares xids across a wrap, and a frozen row is simply old.
CREATE FUNCTION happenstance_frontier() RETURNS bigint
LANGUAGE sql STABLE AS $$
    SELECT coalesce(max(position), 0) FROM event
     WHERE age(xmin) > age(((pg_snapshot_xmin(pg_current_snapshot())::text::numeric % 4294967296)::text)::xid)
$$;
