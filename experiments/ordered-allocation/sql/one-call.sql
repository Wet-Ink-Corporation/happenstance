-- "z": "x"'s ordering and option D's locks, in ONE call instead of seven round
-- trips. The lock is then held for the server's work and the commit, never for the
-- network, and a guard that waited in vain gives its lock up at once.
--
-- VOLATILE is load-bearing: under READ COMMITTED each statement inside takes a
-- fresh snapshot, so the guard runs on one taken after the lock was granted.
-- Returns NULL when the guard is violated, having drawn no position and no xid.
CREATE FUNCTION happenstance_append(
    guarded text[], written text[], guard text, after bigint,
    kind text, payload bytea, labels text[]
) RETURNS bigint
LANGUAGE plpgsql VOLATILE AS $$
DECLARE p bigint; conflict boolean;
BEGIN
    IF current_setting('transaction_isolation') <> 'read committed' THEN
        RAISE EXCEPTION 'happenstance_append: needs READ COMMITTED';
    END IF;
    PERFORM happenstance_lock(guarded, written);
    IF guard IS NOT NULL THEN
        EXECUTE 'SELECT EXISTS (SELECT 1 FROM event WHERE (' || guard || ') AND position > $1)'
           INTO conflict USING after, labels;
        IF conflict THEN RETURN NULL; END IF;
    END IF;
    PERFORM pg_current_xact_id();
    p := nextval('event_position_seq');
    BEGIN  -- the subtransaction whose xid becomes the row's xmin
        INSERT INTO event (position, event_type, data, tags, origin_store, origin_position, recorded_at, write_group)
        SELECT p, kind, payload, labels, v, p, 0, p FROM store_meta WHERE k = 'store_id';
    EXCEPTION WHEN division_by_zero THEN RAISE;  -- any handler opens one; nothing is swallowed
    END;
    RETURN p;
END $$;

-- "v": "z" with the guard as DATA, one element per query item, so that plpgsql keeps
-- one plan for every guard instead of planning each call's SQL text. An item with no
-- tags still matches ('{}' is contained in every array) but would want its own branch.
CREATE FUNCTION happenstance_append_v(
    guarded text[], written text[], items jsonb, after bigint,
    kind text, payload bytea, labels text[]
) RETURNS bigint
LANGUAGE plpgsql VOLATILE AS $$
DECLARE p bigint; conflict boolean;
BEGIN
    IF current_setting('transaction_isolation') <> 'read committed' THEN
        RAISE EXCEPTION 'happenstance_append_v: needs READ COMMITTED';
    END IF;
    PERFORM happenstance_lock(guarded, written);
    IF items IS NOT NULL THEN
        SELECT EXISTS (
            SELECT 1 FROM jsonb_to_recordset(items) AS i(types text[], tags text[]),
                LATERAL (SELECT 1 FROM event e WHERE e.tags @> i.tags AND e.position > after
                            AND (i.types IS NULL OR e.event_type = ANY (i.types)) OFFSET 0) hit
        ) INTO conflict;
        IF conflict THEN RETURN NULL; END IF;
    END IF;
    PERFORM pg_current_xact_id();
    p := nextval('event_position_seq');
    BEGIN  -- the subtransaction whose xid becomes the row's xmin
        INSERT INTO event (position, event_type, data, tags, origin_store, origin_position, recorded_at, write_group)
        SELECT p, kind, payload, labels, v, p, 0, p FROM store_meta WHERE k = 'store_id';
    EXCEPTION WHEN division_by_zero THEN RAISE;  -- any handler opens one; nothing is swallowed
    END;
    RETURN p;
END $$;

-- "w": "z", but a guard first waits SHARED and looks. Every waiter then wakes
-- together when the writer ahead commits, and all but the fresh ones leave at once,
-- instead of taking the exclusive lock one after another to learn the same thing.
CREATE FUNCTION happenstance_append_w(
    guarded text[], written text[], guard text, after bigint,
    kind text, payload bytea, labels text[]
) RETURNS bigint
LANGUAGE plpgsql VOLATILE AS $$
DECLARE p bigint; conflict boolean;
BEGIN
    IF current_setting('transaction_isolation') <> 'read committed' THEN
        RAISE EXCEPTION 'happenstance_append_w: needs READ COMMITTED';
    END IF;
    IF guard IS NOT NULL THEN
        BEGIN
            PERFORM happenstance_lock(ARRAY[]::text[], guarded);
            EXECUTE 'SELECT EXISTS (SELECT 1 FROM event WHERE (' || guard || ') AND position > $1)'
               INTO conflict USING after, labels;
            IF conflict THEN RETURN NULL; END IF;
            RAISE EXCEPTION USING ERRCODE = 'HS001';
        EXCEPTION WHEN SQLSTATE 'HS001' THEN NULL;  -- the rollback is what drops the shared locks
        END;
    END IF;
    PERFORM happenstance_lock(guarded, written);
    IF guard IS NOT NULL THEN
        EXECUTE 'SELECT EXISTS (SELECT 1 FROM event WHERE (' || guard || ') AND position > $1)'
           INTO conflict USING after, labels;
        IF conflict THEN RETURN NULL; END IF;
    END IF;
    PERFORM pg_current_xact_id();
    p := nextval('event_position_seq');
    BEGIN  -- the subtransaction whose xid becomes the row's xmin
        INSERT INTO event (position, event_type, data, tags, origin_store, origin_position, recorded_at, write_group)
        SELECT p, kind, payload, labels, v, p, 0, p FROM store_meta WHERE k = 'store_id';
    EXCEPTION WHEN division_by_zero THEN RAISE;  -- any handler opens one; nothing is swallowed
    END;
    RETURN p;
END $$;
