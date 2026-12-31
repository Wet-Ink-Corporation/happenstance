\set t :hot * 0 + (1 - :hot) * (:client_id * 1000 + random(1, 50))
SELECT happenstance_append_w(ARRAY[]::text[], ARRAY['type=Seat', 'tag=c:' || :t::text], NULL, 0,
 'Seat', convert_to('-1', 'UTF8'), ARRAY['c:' || :t::text]::text[]);
