\set t :hot * 0 + (1 - :hot) * (:client_id * 1000 + random(1, 50))
INSERT INTO event (position, event_type, data, tags, origin_store, origin_position, recorded_at, write_group)
 SELECT p, 'Seat', convert_to('-1', 'UTF8'), ARRAY['c:' || :t::text]::text[], v, p, 0, p
   FROM store_meta, (SELECT nextval('event_position_seq') AS p OFFSET 0) d WHERE k = 'store_id';
