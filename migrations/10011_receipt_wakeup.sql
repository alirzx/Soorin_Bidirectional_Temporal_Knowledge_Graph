-- A completion can race the parent's deferred acknowledgement. Remember it
-- on the running job, or move an already deferred job forward in place.
ALTER TABLE jobs ADD COLUMN soc_dependency_changed boolean NOT NULL DEFAULT false;
CREATE INDEX soorin_submitted_source ON soorin_ingestion_receipts(source_id,kb_id)
    WHERE status='submitted';

CREATE FUNCTION soorin_wake_receipt(target uuid, target_job bigint) RETURNS void
LANGUAGE plpgsql AS $$
BEGIN
    UPDATE jobs SET soc_dependency_changed=(status='running'),
        run_at=CASE WHEN status='queued' THEN clock_timestamp() ELSE run_at END
    WHERE id=target_job AND kind='soc_ingest' AND payload->>'receipt_id'=target::text
      AND ((status='queued' AND failure_class='deferred' AND run_at>clock_timestamp())
           OR (status='running' AND NOT soc_dependency_changed));
    IF FOUND THEN PERFORM pg_notify('utopia_jobs',''); END IF;
END $$;

CREATE FUNCTION soorin_document_ready() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE waiting record;
BEGIN
    FOR waiting IN
        SELECT id,job_id FROM soorin_ingestion_receipts
        WHERE source_id=NEW.source_id AND kb_id=NEW.kb_id AND status='submitted'
          AND NEW.external_key='statements:soorin-soc-v2:' || (payload->>'tenant_id') || ':' ||
              left(encode(sha256(convert_to(source_key,'UTF8')),'hex'),24)
    LOOP
        PERFORM soorin_wake_receipt(waiting.id,waiting.job_id);
    END LOOP;
    RETURN NEW;
END $$;

CREATE TRIGGER soorin_document_ready AFTER UPDATE OF status,graph_status ON documents
FOR EACH ROW WHEN (NEW.deleted_at IS NULL AND NEW.external_key LIKE 'statements:soorin-soc-v2:%'
    AND NEW.status='ready' AND NEW.graph_status='done'
    AND (OLD.status IS DISTINCT FROM NEW.status OR OLD.graph_status IS DISTINCT FROM NEW.graph_status))
EXECUTE FUNCTION soorin_document_ready();

CREATE FUNCTION soorin_revision_ready() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE successor record;
BEGIN
    SELECT id,job_id INTO successor FROM soorin_ingestion_receipts
    WHERE source_id=NEW.source_id AND kb_id=NEW.kb_id AND source_key=NEW.source_key
      AND status IN ('pending','registered') AND id<>NEW.id
    ORDER BY created_at,id LIMIT 1;
    IF FOUND THEN PERFORM soorin_wake_receipt(successor.id,successor.job_id); END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER soorin_revision_ready AFTER UPDATE OF status ON soorin_ingestion_receipts
FOR EACH ROW WHEN (NEW.status IN ('bound','quarantined') AND OLD.status IS DISTINCT FROM NEW.status)
EXECUTE FUNCTION soorin_revision_ready();

CREATE FUNCTION soorin_consume_dependency_change() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.status='queued' AND NEW.failure_class='deferred' THEN
        NEW.run_at := least(NEW.run_at,clock_timestamp());
        PERFORM pg_notify('utopia_jobs','');
    END IF;
    NEW.soc_dependency_changed := false;
    RETURN NEW;
END $$;
CREATE TRIGGER soorin_consume_dependency_change BEFORE UPDATE OF status ON jobs
FOR EACH ROW WHEN (OLD.kind='soc_ingest' AND OLD.status='running' AND OLD.soc_dependency_changed)
EXECUTE FUNCTION soorin_consume_dependency_change();
