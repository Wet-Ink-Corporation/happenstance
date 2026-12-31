-- Migration 5 — the schema version (#579) and the functions every write goes
-- through (#586, ADR-0121), on the event log's lineage.
--
-- # The schema version
--
-- `store_meta` gains a `schema_version` row, four big-endian bytes, which every
-- build from `0.9.0` reads on a handle's first use and again inside every
-- append and every ingest. A build that knows a later version than the row
-- refuses the schema as needing migration; one that knows an earlier version
-- refuses it as unsupported.
--
-- **Stop every `0.8` process, readers included, before this runs.** `0.8` reads
-- no version row, so nothing tells it the schema has moved on. What stops its
-- writers is the other half of this migration: `event.xact_id` loses its
-- default. No `INSERT` a build before `0.9.0` sends names that column, so each
-- fails its `NOT NULL`, whole, rather than landing outside the protocol newer
-- writers follow. Its readers still run.
--
-- To go back to `0.8`, stop every newer process and run
--
--     ALTER TABLE event ALTER COLUMN xact_id SET DEFAULT pg_current_xact_id();
--
-- which costs nothing: it changes the catalogue and no row. Applying this file
-- again takes the default away again.

-- Conditional, because `ALTER TABLE` takes an exclusive lock on `event` whether
-- or not there is a default to drop, and `migration::apply` may run at every
-- start of every process.
DO $default$
BEGIN
    IF EXISTS (
        SELECT 1 FROM pg_attribute
        WHERE attrelid = 'event'::regclass AND attname = 'xact_id' AND atthasdef
    ) THEN
        ALTER TABLE event ALTER COLUMN xact_id DROP DEFAULT;
    END IF;
END
$default$;

-- # The write functions
--
-- Two promises rest on what order a writer does things in, so the order is kept
-- here, once, rather than by each statement a client sends.
--
-- **Position order is visibility order (ES-10).** `nextval` hands out positions
-- outside the transaction, so a writer can hold a low one while a later writer
-- commits a higher one. Every writer therefore
--
--   1. takes its transaction id,
--   2. draws its positions,
--   3. writes its rows inside a SUBTRANSACTION begun after the draw, whose id
--      Postgres stores on each row as `xmin`.
--
-- Take a committed row at P whose `xmin` is below every running transaction.
-- Whoever drew a position below P took its transaction id before that draw,
-- which came before P's draw, which came before that `xmin`. So it has finished
-- too, and nothing can appear below P any more. A reader finds the highest such
-- row and reads everything up to it.
--
-- **Nothing may update a row of `event` while a writer runs**, except in such a
-- subtransaction of the row's own writer. An update puts the id of whoever makes
-- it on the row, and one that is older than the row's draw breaks the argument
-- above, whichever transaction it belongs to: a reader is shown the row while a
-- lower position is still to come. To repair rows by hand, stop every writer
-- first.
--
-- **An append condition holds until its append commits.** A writer takes one
-- shared lock per event type and per tag it writes. A guard takes the same locks
-- exclusively, one tag per query item, or each of the item's types if it names
-- no tag. An event the item matches carries that tag or type, so its writer has
-- either committed, and the guard sees it, or waits for the guard. Shared locks
-- do not conflict, so writers do not wait for each other. The exception is a
-- write of very many names: see `event_take_keys`.
--
-- **To write rows of your own,** call `event_append`, which is the whole order in
-- one statement. In a transaction that does something else besides, at READ
-- COMMITTED: `event_take_keys` with the types and tags of every row, then
-- `event_draw`, then a `SAVEPOINT`, then `event_write`. Without the first, an
-- append condition does not see the rows coming.
--
-- `CREATE OR REPLACE`, because an earlier `apply` may have run. All of them run
-- as the caller and find `event` on the caller's `search_path`, as every other
-- statement this crate sends does.

-- Whether every transaction older than `written`, a row's `xmin`, had finished
-- when the snapshot `seen` was taken. `written` must be visible to `seen` and must
-- not be the caller's own.
--
-- `xmin` is 32 bits, wraps, and keeps its value after the row is frozen, so an
-- old row's may be any number at all: asking which of two ids is older gives the
-- wrong answer once two billion transactions lie between them, and would hide a
-- log nobody had written to since. This asks instead whether `written` is among
-- the few ids that were unfinished or newer, from the snapshot's `xmin` up to
-- its `xmax`, which has the same answer wherever the counter stands. An old row
-- can be mistaken for a new one only while its number is reused inside that
-- range, and is then shown a moment late.
CREATE OR REPLACE FUNCTION event_settled(written xid, seen pg_snapshot)
    RETURNS boolean
    LANGUAGE sql IMMUTABLE PARALLEL SAFE
    AS $settled$
    SELECT mod(
        4294967296 + written::text::bigint
            - mod(pg_snapshot_xmin(seen)::text::bigint, 4294967296),
        4294967296
    ) >= pg_snapshot_xmax(seen)::text::bigint - pg_snapshot_xmin(seen)::text::bigint
$settled$;

-- Takes the locks one write needs, all at once and in key order, so that no two
-- writers can wait for each other. They are released at the end of the
-- transaction.
--
-- Every write also takes the key '*', shared. A write that would need more keys
-- than half of `max_locks_per_transaction`, 32 of them on a stock server, takes
-- '*' alone and exclusively, so
-- one large batch waits for every other writer rather than exhausting the
-- server's lock table. So does a guard on every event, which passes '*' itself.
--
-- The hash is seeded with the table's oid, so two stores in one database do not
-- share keys. Two names that hash alike cost a wait and never a missed conflict.
CREATE OR REPLACE FUNCTION event_take_keys(guarded text[], new_types text[], new_tags text[])
    RETURNS void
    LANGUAGE plpgsql VOLATILE
    AS $keys$
DECLARE
    log CONSTANT bigint := 'event'::regclass::oid::bigint;
    every CONSTANT bigint := hashtextextended('*', log);
    wanted bigint[];
    exclusively boolean[];
BEGIN
    SELECT array_agg(key ORDER BY key), array_agg(exclusive ORDER BY key)
      INTO wanted, exclusively
      FROM (
          SELECT hashtextextended(name, log) AS key, bool_or(held) AS exclusive
          FROM (
              SELECT '*' AS name, false AS held
              UNION ALL SELECT unnest(guarded), true
              UNION ALL SELECT 'type:' || unnest(new_types), false
              UNION ALL SELECT 'tag:' || unnest(new_tags), false
          ) AS names
          GROUP BY 1
      ) AS keys;

    IF '*' = ANY (guarded)
       OR cardinality(wanted) > current_setting('max_locks_per_transaction')::integer / 2
    THEN
        PERFORM pg_advisory_xact_lock(every);
        RETURN;
    END IF;

    FOR i IN 1 .. cardinality(wanted) LOOP
        IF exclusively[i] THEN
            PERFORM pg_advisory_xact_lock(wanted[i]);
        ELSE
            PERFORM pg_advisory_xact_lock_shared(wanted[i]);
        END IF;
    END LOOP;
END
$keys$;

-- Takes the transaction id and then draws `wanted` positions, in that order, with
-- no other writer's between them.
--
-- A reader stops at a position, so a batch with another writer's position inside
-- it could be read in part: its rows are settled together, but a row of the other
-- writer's may settle first and carry the reader past only some of them. So a
-- draw is made beside other draws, and looked at. If another cut into it, its
-- positions are thrown away, which leaves a gap, and it is made again alone.
--
-- Either lock is released before this returns, by rolling back the subtransaction
-- it was taken in. `nextval` is never rolled back, and neither are the variables,
-- so the positions stay. It is the last lock a writer takes, so nothing it could
-- wait for can be waiting for it.
CREATE OR REPLACE FUNCTION event_draw(wanted integer)
    RETURNS bigint[]
    LANGUAGE plpgsql VOLATILE
    AS $draw$
DECLARE
    line CONSTANT bigint := hashtextextended('draw', 'event'::regclass::oid::bigint);
    alone boolean;
    drawn bigint[];
BEGIN
    PERFORM pg_current_xact_id();
    FOREACH alone IN ARRAY ARRAY[false, true] LOOP
        BEGIN
            IF alone THEN
                PERFORM pg_advisory_xact_lock(line);
            ELSE
                PERFORM pg_advisory_xact_lock_shared(line);
            END IF;
            SELECT coalesce(array_agg(nextval('event_position_seq')), '{}') INTO drawn
            FROM generate_series(1, wanted);
            RAISE EXCEPTION 'drawn' USING ERRCODE = 'HS004';
        EXCEPTION WHEN SQLSTATE 'HS004' THEN
            -- Not a failure: it is how the lock is given back.
            NULL;
        END;
        IF wanted < 2 OR drawn[wanted] - drawn[1] = wanted - 1 THEN
            RETURN drawn;
        END IF;
    END LOOP;
    -- Made alone and still cut: something draws without this function, or the
    -- sequence was altered.
    RAISE EXCEPTION 'event_position_seq did not give % consecutive positions', wanted
        USING ERRCODE = '55000',
              HINT = 'Draw positions only with event_draw, and leave the sequence with INCREMENT 1 and CACHE 1.';
END
$draw$;

-- The one `INSERT` into `event`, for an append and an ingest alike. Returns the
-- positions that landed: a row whose origin the log already holds is skipped.
--
-- CALL IT IN A SUBTRANSACTION BEGUN AFTER THE DRAW, as described above.
--
-- `tag_from` and `tag_to` cut each event's tags out of `new_tags`, because an
-- array of arrays cannot hold rows of different lengths. With no `new_group` the
-- rows are an ingested group's: it is named by the lowest position that landed,
-- which is not known before the insert, and its first row keeps `new_guard`.
CREATE OR REPLACE FUNCTION event_write(
    drawn bigint[],
    new_types text[],
    new_data bytea[],
    new_metadata bytea[],
    new_tags text[],
    tag_from integer[],
    tag_to integer[],
    new_stores bytea[],
    new_origins bigint[],
    new_times bigint[],
    new_group bigint,
    new_guard bytea
)
    RETURNS bigint[]
    LANGUAGE plpgsql VOLATILE
    AS $write$
DECLARE
    landed bigint[];
BEGIN
    WITH written AS (
        INSERT INTO event (
            position, event_type, data, metadata, tags,
            origin_store, origin_position, recorded_at, write_group, xact_id
        )
        SELECT n.p, n.t, n.d, n.m, new_tags[n.a : n.b],
               n.s, n.o, n.r, new_group, pg_current_xact_id()
        FROM unnest(
            drawn, new_types, new_data, new_metadata, tag_from, tag_to,
            new_stores, new_origins, new_times
        ) AS n(p, t, d, m, a, b, s, o, r)
        ON CONFLICT (origin_store, origin_position)
            WHERE origin_store IS NOT NULL AND origin_position IS NOT NULL
            DO NOTHING
        RETURNING position
    )
    SELECT array_agg(position ORDER BY position) INTO landed FROM written;

    IF new_group IS NULL AND landed IS NOT NULL THEN
        UPDATE event
        SET write_group = landed[1],
            group_guard = CASE WHEN position = landed[1] THEN new_guard END
        WHERE position = ANY (landed);
    END IF;
    RETURN coalesce(landed, '{}');
END
$write$;

-- One append, whole: the locks, the condition, the draw and the rows, in one
-- round trip, so a lock is held for the server's work and never for the network.
--
-- `guard` is a query returning the highest position that violates the condition,
-- with its values in `guard_values` as `$1`; `guarded` names what it locks. A
-- violated guard returns before anything is drawn or written.
--
-- `version` and `identity` are what `store_meta` holds. If either is not what
-- the caller needs, nothing is written and the caller reports it.
--
-- VOLATILE is what makes the guard right: each statement below takes a new
-- snapshot, so the guard is read after its locks are held. That is true at READ
-- COMMITTED only, and at any higher level this refuses.
CREATE OR REPLACE FUNCTION event_append(
    required integer,
    guarded text[],
    guard text,
    guard_values text[],
    new_types text[],
    new_data bytea[],
    new_metadata bytea[],
    new_tags text[],
    tag_from integer[],
    tag_to integer[],
    new_time bigint,
    OUT version bytea,
    OUT identity bytea,
    OUT violated bigint,
    OUT last bigint
)
    LANGUAGE plpgsql VOLATILE
    AS $append$
DECLARE
    batch CONSTANT integer := cardinality(new_types);
    drawn bigint[];
    landed bigint[];
BEGIN
    IF current_setting('transaction_isolation') NOT IN ('read committed', 'read uncommitted') THEN
        RAISE EXCEPTION 'event_append needs READ COMMITTED' USING ERRCODE = 'HS003';
    END IF;

    PERFORM event_take_keys(guarded, new_types, new_tags);

    SELECT (SELECT v FROM store_meta WHERE k = 'schema_version'),
           (SELECT v FROM store_meta WHERE k = 'store_id')
      INTO version, identity;
    IF version IS DISTINCT FROM int4send(required)
       OR octet_length(identity) IS DISTINCT FROM 16
    THEN
        RETURN;
    END IF;

    IF guard IS NOT NULL THEN
        EXECUTE guard INTO violated USING guard_values;
        IF violated IS NOT NULL THEN
            RETURN;
        END IF;
    END IF;

    drawn := event_draw(batch);
    BEGIN
        landed := event_write(
            drawn, new_types, new_data, new_metadata, new_tags, tag_from, tag_to,
            array_fill(identity, ARRAY[batch]), drawn,
            array_fill(new_time, ARRAY[batch]), drawn[1], NULL
        );
    -- A block opens a subtransaction only if it can handle an error. This one
    -- hands back the one thing it catches.
    EXCEPTION WHEN unique_violation THEN
        RAISE;
    END;
    IF cardinality(landed) <> batch THEN
        RAISE EXCEPTION 'the log already holds an event under an identity it has just minted'
            USING ERRCODE = 'unique_violation';
    END IF;
    last := drawn[batch];
END
$append$;

-- What an ingest does before its first row: the record of removed events is
-- locked against a removal, the call's snapshot is taken, the locks for
-- everything the call carries are taken, and every position it could need is
-- drawn. The rows then go through `event_write`, in one subtransaction the
-- client opens after this returns.
--
-- `drawn` is NULL if any removal is on record: the client drops what was removed
-- from the call first, and then calls `event_draw` for the rest.
--
-- `snapshot` comes before the locks, so it is what was committed when the call
-- began.
CREATE OR REPLACE FUNCTION event_begin_ingest(
    required integer,
    new_types text[],
    new_tags text[],
    wanted integer,
    OUT version bytea,
    OUT identity bytea,
    OUT snapshot text,
    OUT any_removed boolean,
    OUT drawn bigint[]
)
    LANGUAGE plpgsql VOLATILE
    AS $ingest$
BEGIN
    LOCK TABLE event_removed IN SHARE MODE;
    snapshot := pg_current_snapshot()::text;
    PERFORM event_take_keys('{}', new_types, new_tags);

    SELECT (SELECT v FROM store_meta WHERE k = 'schema_version'),
           (SELECT v FROM store_meta WHERE k = 'store_id'),
           EXISTS (SELECT 1 FROM event_removed)
      INTO version, identity, any_removed;
    IF version IS DISTINCT FROM int4send(required)
       OR octet_length(identity) IS DISTINCT FROM 16
    THEN
        RETURN;
    END IF;
    IF NOT any_removed THEN
        drawn := event_draw(wanted);
    END IF;
END
$ingest$;

-- Raised and never lowered: a tool that applies this file to a schema a later
-- migration has reached leaves the later number standing.
INSERT INTO store_meta (k, v)
VALUES ('schema_version', int4send(4))
ON CONFLICT (k) DO UPDATE SET v = EXCLUDED.v
WHERE store_meta.v < EXCLUDED.v;
