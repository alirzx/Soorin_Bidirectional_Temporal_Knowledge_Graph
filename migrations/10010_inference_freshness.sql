-- The previous runtime wrote this timestamp before attempting inference.
ALTER TABLE knowledge_bases
    ADD COLUMN last_inference_attempt_at timestamptz,
    ADD COLUMN inference_input_generation bigint NOT NULL DEFAULT 0,
    ADD COLUMN inference_applied_generation bigint NOT NULL DEFAULT -1;

UPDATE knowledge_bases SET last_inference_attempt_at = last_inference_at, last_inference_at = NULL
    WHERE last_inference_at IS NOT NULL;

-- Track committed asserted input, including invalidation and retraction.
-- Current inference output is stored in derived_facts and cannot retrigger this.
CREATE FUNCTION note_asserted_fact_change() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE affected uuid[];
BEGIN
    IF TG_OP = 'INSERT' THEN
        SELECT array_agg(DISTINCT kb_id) INTO affected FROM new_facts WHERE derived_by_rule IS NULL;
    ELSIF TG_OP = 'DELETE' THEN
        SELECT array_agg(DISTINCT kb_id) INTO affected FROM old_facts WHERE derived_by_rule IS NULL;
    ELSE
        SELECT array_agg(DISTINCT kb_id) INTO affected FROM (
            SELECT o.kb_id FROM old_facts o JOIN new_facts n USING (id)
              WHERE o.derived_by_rule IS NULL AND o IS DISTINCT FROM n
            UNION
            SELECT n.kb_id FROM new_facts n JOIN old_facts o USING (id)
              WHERE n.derived_by_rule IS NULL AND o IS DISTINCT FROM n
            UNION
            SELECT kb_id FROM old_facts o WHERE o.derived_by_rule IS NULL
              AND NOT EXISTS (SELECT 1 FROM new_facts n WHERE n.id=o.id)
            UNION
            SELECT kb_id FROM new_facts n WHERE n.derived_by_rule IS NULL
              AND NOT EXISTS (SELECT 1 FROM old_facts o WHERE o.id=n.id)
        ) changed;
    END IF;

    -- A cross-KB statement takes row locks in a stable order.
    PERFORM id FROM knowledge_bases WHERE id = ANY(affected) ORDER BY id FOR NO KEY UPDATE;
    UPDATE knowledge_bases SET inference_input_generation = inference_input_generation + 1
      WHERE id = ANY(affected);
    RETURN NULL;
END
$$;

CREATE TRIGGER inference_fact_insert AFTER INSERT ON facts
    REFERENCING NEW TABLE AS new_facts FOR EACH STATEMENT EXECUTE FUNCTION note_asserted_fact_change();
CREATE TRIGGER inference_fact_update AFTER UPDATE ON facts
    REFERENCING OLD TABLE AS old_facts NEW TABLE AS new_facts
    FOR EACH STATEMENT EXECUTE FUNCTION note_asserted_fact_change();
CREATE TRIGGER inference_fact_delete AFTER DELETE ON facts
    REFERENCING OLD TABLE AS old_facts FOR EACH STATEMENT EXECUTE FUNCTION note_asserted_fact_change();
