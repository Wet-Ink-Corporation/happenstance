-- What `migration::apply` sends before the migrations, in the same batch and so
-- in the same implicit transaction: a refusal here leaves the schema untouched.
--
-- Not a migration. A tool that applies `migrations/` itself does its own
-- version keeping, and needs none of this.
--
-- `DETAIL` carries what the caller's typed error reports. The two codes are
-- this crate's own: Postgres assigns no class `HS`.

-- One `apply` at a time in this database, until its transaction ends. Every process
-- may run it at start, and two at once would take the same tables' locks in an order
-- that can deadlock.
SELECT pg_advisory_xact_lock(hashtextextended('happenstance:migrate', 0));

DO $guard$
DECLARE
    stored bytea;
BEGIN
    -- `CREATE TABLE IF NOT EXISTS event` accepts any relation of that name. The
    -- eight columns are migration 1's, and `xact_id` with the origin pair is what no
    -- unrelated table has. Looked up in the schema the `CREATE` would write to, so an
    -- `event` further along the `search_path` is not mistaken for this one.
    IF EXISTS (
        SELECT 1
        FROM pg_catalog.pg_class c
        JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
        WHERE n.nspname = current_schema()
          AND c.relname = 'event'
          AND (
              c.relkind NOT IN ('r', 'p')
              OR (
                  SELECT count(*)
                  FROM pg_catalog.pg_attribute a
                  WHERE a.attrelid = c.oid
                    AND a.attnum > 0
                    AND NOT a.attisdropped
                    AND a.attname IN (
                        'position', 'event_type', 'data', 'tags', 'origin_store',
                        'origin_position', 'recorded_at', 'xact_id'
                    )
              ) < 8
          )
    ) THEN
        RAISE EXCEPTION 'schema "%" holds an unrelated relation called "event"', current_schema()
            USING ERRCODE = 'HS002', DETAIL = current_schema();
    END IF;

    -- With no schema on the `search_path` there is nothing to check, and the first
    -- `CREATE` says so better than `format` would.
    IF current_schema() IS NOT NULL
       AND to_regclass(format('%I.store_meta', current_schema())) IS NOT NULL
    THEN
        SELECT v INTO stored FROM store_meta WHERE k = 'schema_version';
        IF octet_length(stored) <> 4 THEN
            RAISE EXCEPTION 'the stored schema version is % bytes, not 4', octet_length(stored)
                USING ERRCODE = 'data_corrupted';
        END IF;
        -- Four big-endian bytes, so byte order is number order.
        IF stored > int4send(4) THEN
            RAISE EXCEPTION 'the event log was migrated by a newer build'
                USING ERRCODE = 'HS001', DETAIL = encode(stored, 'hex');
        END IF;
    END IF;
END
$guard$;
