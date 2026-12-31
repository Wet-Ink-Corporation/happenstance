-- What an append condition's guard costs on a log of 1,000,000 events (#604).
-- Run from this directory: psql "$URL" -qX -f guard.sql
-- It creates the schema `guard_on_a_long_log`, and drops it at the end.
\set ON_ERROR_STOP 1
\pset footer off
SET client_min_messages = warning;
DROP SCHEMA IF EXISTS guard_on_a_long_log CASCADE;
CREATE SCHEMA guard_on_a_long_log;
SET search_path = guard_on_a_long_log;
\i ../../crates/happenstance-postgres/migrations/0001_event_log.sql
SET synchronous_commit = off;

-- Ten types and four regions in turn, a thousand customers, five events an
-- order. `era:old` and `Retired` were common and stopped at the 200,000th event.
-- One event carries `seat:early`, the 1,000th. `era:current` is on every event
-- but the newest 2,000.
INSERT INTO event (position, event_type, data, tags, recorded_at)
SELECT nextval('event_position_seq'),
       CASE WHEN g <= 200000 AND g % 10 = 0 THEN 'Retired' ELSE 'Type' || (g % 10) END,
       '\x00'::bytea || decode(md5(g::text), 'hex'),
       ARRAY['region:' || (g % 4), 'customer:' || (g % 1000), 'order:' || (g / 5)]
         || CASE WHEN g = 1000 THEN ARRAY['seat:early'] ELSE '{}' END
         || CASE WHEN g <= 200000 THEN ARRAY['era:old'] ELSE '{}' END
         || CASE WHEN g <= 998000 THEN ARRAY['era:current'] ELSE '{}' END,
       g
FROM generate_series(1, 1000000) g;
VACUUM ANALYZE event;

CREATE TABLE guards (n serial, condition text, predicate text, after bigint);
INSERT INTO guards (condition, predicate, after) VALUES
  ('a common tag',                     'tags @> ARRAY[''region:1'']', 0),
  ('a tag on one event in 1,000',      'tags @> ARRAY[''customer:7'']', 0),
  ('a tag on one event, the 1,000th',  'tags @> ARRAY[''seat:early'']', 0),
  ('a tag no event carries',           'tags @> ARRAY[''seat:none'']', 0),
  ('the same, after the 500,000th',    'tags @> ARRAY[''seat:none'']', 500000),
  ('the same, ten events from the end', 'tags @> ARRAY[''seat:none'']', 999990),
  ('a type with a tag nothing carries', 'event_type IN (''Type3'') AND tags @> ARRAY[''seat:none'']', 0),
  ('two common tags, never together',  'tags @> ARRAY[''region:1'', ''customer:2'']', 0),
  ('a common tag no longer used',      'tags @> ARRAY[''era:old'']', 0),
  ('on every event but the newest 2,000', 'tags @> ARRAY[''era:current'']', 0),
  ('the same, after the 990,000th',    'tags @> ARRAY[''era:current'']', 990000),
  ('a common type',                    'event_type IN (''Type1'')', 0),
  ('a common type no longer used',     'event_type IN (''Retired'')', 0),
  ('every event',                      'TRUE', 0);

-- The best of five, planning included, because the append function plans a guard
-- on every call. Milliseconds.
CREATE FUNCTION took(query text) RETURNS numeric LANGUAGE plpgsql AS $$
DECLARE
    began timestamptz;
    answer bigint;
    best float := 'infinity';
BEGIN
    FOR i IN 1..5 LOOP
        began := clock_timestamp();
        EXECUTE query INTO answer;
        best := least(best, extract(epoch FROM clock_timestamp() - began) * 1000);
    END LOOP;
    RETURN round(best::numeric, 2);
END $$;

SELECT current_setting('server_version') AS "PostgreSQL", count(*) AS events,
       pg_size_pretty(pg_total_relation_size('event')) AS size
FROM event;

SELECT condition,
       took(format('SELECT max(position) FROM event WHERE (%s) AND position > %s', predicate, after))
           AS "one max, ms",
       took(format('SELECT coalesce('
           '(SELECT max(position) FROM (SELECT position, event_type, tags FROM event '
           'WHERE position > %2$s ORDER BY position DESC LIMIT 1024) AS newest WHERE (%1$s)), '
           '(SELECT max(position) FROM (SELECT position FROM event '
           'WHERE (%1$s) AND position > %2$s OFFSET 0) AS held))', predicate, after))
           AS "newest, then an index, ms"
FROM guards ORDER BY n;

DROP SCHEMA guard_on_a_long_log CASCADE;
