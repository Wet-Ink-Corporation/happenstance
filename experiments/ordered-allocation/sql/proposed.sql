-- ADR-0121's two mechanisms, over the shipped migrations. A prototype for
-- measurement: not a migration.

-- Option A. Draws n positions with the transaction's xid assigned first, inside
-- a store-wide critical section that ends before the function returns.
CREATE FUNCTION happenstance_allocate(n int) RETURNS bigint[]
LANGUAGE plpgsql VOLATILE AS $$
DECLARE
    k CONSTANT bigint := hashtextextended('happenstance:allocate', 0);
    drawn bigint[];
BEGIN
    IF pg_current_xact_id_if_assigned() IS NOT NULL THEN
        RAISE EXCEPTION 'happenstance_allocate: this transaction already holds an xid';
    END IF;
    PERFORM pg_advisory_lock(k);
    BEGIN
        PERFORM pg_current_xact_id();
        SELECT array_agg(nextval('event_position_seq')) INTO drawn FROM generate_series(1, n);
    -- OTHERS does not match a cancelled query, and a session lock outlives the
    -- transaction, so a cancel here would leave the store locked without it.
    EXCEPTION WHEN query_canceled OR OTHERS THEN
        PERFORM pg_advisory_unlock(k);
        RAISE;
    END;
    PERFORM pg_advisory_unlock(k);
    RETURN drawn;
END $$;

-- Option D. Takes every key once, in key order, exclusive where a guard names it
-- and shared where only a write does. The store-wide key G is always shared here:
-- the escalation path is not measured.
CREATE FUNCTION happenstance_lock(guarded text[], written text[]) RETURNS void
LANGUAGE plpgsql VOLATILE AS $$
DECLARE r record;
BEGIN
    FOR r IN
        SELECT hashtextextended(name, 0) AS k, bool_or(ex) AS ex
        FROM (SELECT unnest(guarded) AS name, true AS ex
              UNION ALL SELECT unnest(written), false
              UNION ALL SELECT 'happenstance:G', false) AS wanted
        GROUP BY 1 ORDER BY 1
    LOOP
        IF r.ex THEN PERFORM pg_advisory_xact_lock(r.k);
        ELSE PERFORM pg_advisory_xact_lock_shared(r.k);
        END IF;
    END LOOP;
END $$;
