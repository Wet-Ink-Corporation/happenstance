\set t :hot * 0 + (1 - :hot) * (:client_id * 1000 + random(1, 50))
BEGIN;
SELECT happenstance_lock(ARRAY[]::text[], ARRAY['type=Seat', 'tag=c:' || :t::text]);
SELECT encode(v, 'hex') AS store FROM store_meta WHERE k = 'store_id' \gset
SELECT (happenstance_draw(1))[1] AS p \gset
SAVEPOINT s;
INSERT INTO event (position, event_type, data, tags, origin_store, origin_position, recorded_at, write_group)
 VALUES (:p, 'Seat', convert_to('-1', 'UTF8'), ARRAY['c:' || :t::text]::text[], decode(:store::text, 'hex'), :p, 0, :p);
COMMIT;
