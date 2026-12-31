-- Migration 5 — the schema version (#579), on the event log's lineage.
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

-- Raised and never lowered: a tool that applies this file to a schema a later
-- migration has reached leaves the later number standing.
INSERT INTO store_meta (k, v)
VALUES ('schema_version', int4send(4))
ON CONFLICT (k) DO UPDATE SET v = EXCLUDED.v
WHERE store_meta.v < EXCLUDED.v;
