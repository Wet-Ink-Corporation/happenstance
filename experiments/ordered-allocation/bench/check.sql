-- Conditional appends whose guard was already false when they took their
-- position: a matching event sits above the `after` they checked and below them.
SELECT count(*) FROM event e
 WHERE convert_from(e.data, 'UTF8')::bigint >= 0
   AND EXISTS (SELECT 1 FROM event o WHERE o.tags = e.tags AND o.position < e.position
                 AND o.position > convert_from(e.data, 'UTF8')::bigint);
