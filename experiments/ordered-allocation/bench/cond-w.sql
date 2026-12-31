\set t :hot * 0 + (1 - :hot) * (:client_id * 1000 + random(1, 50))
SELECT coalesce(max(position), 0) AS after FROM event
 WHERE (event_type IN ('Seat') AND tags @> ARRAY['c:' || :t::text]::text[])
   AND position <= (SELECT position FROM event WHERE age(xmin) > age(((pg_snapshot_xmin(pg_current_snapshot())::text::numeric % 4294967296)::text)::xid) ORDER BY position DESC LIMIT 1) \gset
SELECT happenstance_append_w(ARRAY['tag=c:' || :t::text]::text[], ARRAY['type=Seat', 'tag=c:' || :t::text],
 'event_type IN (''Seat'') AND tags @> $2', :after,
 'Seat', convert_to(:after::text, 'UTF8'), ARRAY['c:' || :t::text]::text[]);
