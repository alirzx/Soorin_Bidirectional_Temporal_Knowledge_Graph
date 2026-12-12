-- Invoke psql -X -v kb_id=<uuid> -v batch=20 -f scripts/review_periodic_inference.sql
-- Apply only reviewed IDs with -v apply=true -v reviewed_ids=123,124.
\set ON_ERROR_STOP on
\if :{?apply}
\else
\set apply false
\endif
BEGIN;
SET LOCAL lock_timeout='3s';
SET LOCAL statement_timeout='15s';
-- Exact legacy payload; custom parameters, manual API calls and running work are excluded.
CREATE TEMP TABLE reviewed_inference ON COMMIT DROP AS
SELECT id, first_value(id) OVER (ORDER BY id) AS keeper
FROM jobs WHERE kind='materialize_inferences' AND status='queued' AND attempts=0
AND payload=jsonb_build_object('kb_id', :'kb_id'::uuid);
SELECT id, keeper FROM reviewed_inference WHERE id<>keeper ORDER BY id LIMIT LEAST(100,GREATEST(0,:'batch'::integer));
\if :apply
-- Acquire the keeper first. If claimed concurrently the whole batch becomes a no-op.
WITH keeper AS MATERIALIZED (
 SELECT j.id FROM jobs j JOIN reviewed_inference r ON r.keeper=r.id AND r.id=j.id
 WHERE j.status='queued' AND j.attempts=0 AND j.kind='materialize_inferences'
   AND j.payload=jsonb_build_object('kb_id', :'kb_id'::uuid) FOR UPDATE OF j SKIP LOCKED
), selected AS (
 SELECT j.id,k.id AS keeper FROM jobs j JOIN reviewed_inference r ON j.id=r.id
 JOIN keeper k ON k.id=r.keeper AND k.id<>j.id
 WHERE j.id = ANY(string_to_array(:'reviewed_ids', ',')::bigint[])
 AND j.status='queued' AND j.attempts=0 AND j.kind='materialize_inferences'
 AND j.payload=jsonb_build_object('kb_id', :'kb_id'::uuid)
 ORDER BY j.id LIMIT LEAST(100,GREATEST(0,:'batch'::integer)) FOR UPDATE OF j SKIP LOCKED
)
UPDATE jobs SET status='done',updated_at=now(),
 payload=jobs.payload || jsonb_build_object('superseded_by',s.keeper,'recovery','duplicate_periodic','operator',current_user)
FROM selected s WHERE jobs.id=s.id RETURNING jobs.id,s.keeper;
COMMIT;
\else
ROLLBACK;
\endif
