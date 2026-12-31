\set t :hot * 0 + (1 - :hot) * (:client_id * 1000 + random(1, 50))
SELECT coalesce(max(position), 0) AS after FROM event
 WHERE (event_type IN ('Seat') AND tags @> ARRAY['c:' || :t::text]::text[])
   AND xact_id < pg_snapshot_xmin(pg_current_snapshot()) \gset
BEGIN ISOLATION LEVEL SERIALIZABLE;
SELECT encode(v, 'hex') AS store FROM store_meta WHERE k = 'store_id' \gset
SELECT (coalesce(max(position), 0) > 0)::int AS conflict FROM event
 WHERE (event_type IN ('Seat') AND tags @> ARRAY['c:' || :t::text]::text[]) AND position > :after \gset
\if :conflict
ROLLBACK;
\else
SELECT nextval('event_position_seq') AS p FROM generate_series(1, 1) \gset
INSERT INTO event (position, event_type, data, tags, origin_store, origin_position, recorded_at, write_group)
 VALUES (:p, 'Seat', convert_to(:after::text, 'UTF8'), ARRAY['c:' || :t::text]::text[], decode(:store::text, 'hex'), :p, 0, :p);
COMMIT;
\endif
