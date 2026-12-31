-- What reading a log of 1,000,000 events to its end costs, in one statement and
-- in pages of 1,024 (#601).
-- Run from this directory: psql "$URL" -qX -f replay.sql
-- It creates the schema `replay_in_pages`, and drops it at the end.
\set ON_ERROR_STOP 1
\pset footer off
SET client_min_messages = warning;
DROP SCHEMA IF EXISTS replay_in_pages CASCADE;
CREATE SCHEMA replay_in_pages;
SET search_path = replay_in_pages;
\i ../../crates/happenstance-postgres/migrations/0001_event_log.sql
SET synchronous_commit = off;

-- Ten types and four regions in turn, twenty depots, a thousand customers, five
-- events an order.
INSERT INTO event (position, event_type, data, tags, recorded_at)
SELECT nextval('event_position_seq'), 'Type' || (g % 10),
       '\x00'::bytea || decode(md5(g::text), 'hex'),
       ARRAY['region:' || (g % 4), 'depot:' || (g % 20), 'customer:' || (g % 1000),
             'order:' || (g / 5)],
       g
FROM generate_series(1, 1000000) g;
VACUUM ANALYZE event;

-- The adapter's statement for one page: the ceiling is a number here, because
-- what the first page pays for it does not grow with the log.
CREATE FUNCTION page(predicate text, passed bigint, ceiling bigint) RETURNS text
LANGUAGE sql AS $$
SELECT format(
    'WITH top AS (SELECT %3$s::bigint AS position), '
    'page AS (SELECT position, event_type, data, metadata, tags, recorded_at FROM event '
    'WHERE (%1$s) AND position <= %3$s AND position > %2$s ORDER BY position ASC LIMIT 1024), '
    'sized AS (SELECT *, count(*) OVER () AS matched, row_number() OVER so_far AS nth, '
    'sum(octet_length(data) + coalesce(octet_length(metadata), 0) '
    '+ octet_length(array_to_string(tags, ''''))) OVER so_far AS through FROM page '
    'WINDOW so_far AS (ORDER BY position ASC ROWS UNBOUNDED PRECEDING)) '
    'SELECT position, event_type, data, metadata, tags, recorded_at, '
    'CASE WHEN matched = 1024 OR count(*) OVER () < matched '
    'THEN (SELECT position FROM top) END AS ceiling '
    'FROM sized WHERE nth = 1 OR through <= 8388608 ORDER BY position ASC',
    predicate, passed, ceiling)
$$;

CREATE TABLE replays (n serial, query text, predicate text);
INSERT INTO replays (query, predicate) VALUES
  ('every event',                    'TRUE'),
  ('a tag on one event in 4',        'tags @> ARRAY[''region:1'']'),
  ('a tag on one event in 20',       'tags @> ARRAY[''depot:7'']'),
  ('a tag on one event in 1,000',    'tags @> ARRAY[''customer:7'']'),
  ('a type on one event in 10',      'event_type IN (''Type3'')'),
  ('two tags, one event in 20',      'tags @> ARRAY[''region:3'', ''depot:7'']'),
  ('a tag no event carries',         'tags @> ARRAY[''depot:none'']');

CREATE TABLE results (n int, events bigint, whole float, paged float, pages int, slowest float);
DO $$
DECLARE
    r record;
    e record;
    began timestamptz;
    turned timestamptz;
    whole float;
    seen bigint;
    here int;
    pages int;
    passed bigint;
    slowest float;
    ceiling bigint := (SELECT max(position) FROM event);
BEGIN
    FOR r IN SELECT * FROM replays ORDER BY replays.n LOOP
        began := clock_timestamp();
        FOR e IN EXECUTE format('SELECT position, event_type, data, metadata, tags, recorded_at '
            'FROM event WHERE (%s) AND position <= %s ORDER BY position ASC', r.predicate, ceiling)
        LOOP END LOOP;
        whole := extract(epoch FROM clock_timestamp() - began) * 1000;

        began := clock_timestamp();
        seen := 0; pages := 0; passed := 0; slowest := 0;
        LOOP
            here := 0;
            turned := clock_timestamp();
            FOR e IN EXECUTE page(r.predicate, passed, ceiling) LOOP
                here := here + 1;
                passed := e.position;
            END LOOP;
            pages := pages + 1;
            seen := seen + here;
            slowest := greatest(slowest, extract(epoch FROM clock_timestamp() - turned) * 1000);
            EXIT WHEN here < 1024;
        END LOOP;
        INSERT INTO results VALUES (r.n, seen, whole,
            extract(epoch FROM clock_timestamp() - began) * 1000, pages, slowest);
    END LOOP;
END $$;

SELECT current_setting('server_version') AS "PostgreSQL", count(*) AS events,
       pg_size_pretty(pg_total_relation_size('event')) AS size
FROM event;
SELECT query, events AS found, round(whole::numeric) AS "one statement, ms",
       round(paged::numeric) AS "in pages, ms", pages, round(slowest::numeric, 1) AS "slowest page, ms"
FROM replays JOIN results USING (n) ORDER BY n;

DROP SCHEMA replay_in_pages CASCADE;
