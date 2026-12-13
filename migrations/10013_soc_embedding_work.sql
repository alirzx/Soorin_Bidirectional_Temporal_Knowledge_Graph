-- One durable allowance per occurrence version. Chunk references are hints:
-- chunk reclamation, retries and model changes cannot reset accounting.
CREATE TABLE soorin_soc_embedding_work (
    document_id uuid NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    version integer NOT NULL,
    chunk_id uuid NOT NULL,
    kb_id uuid NOT NULL,
    source_id uuid NOT NULL,
    digest text NOT NULL,
    attempts integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    charged_ms bigint NOT NULL DEFAULT 0 CHECK (charged_ms >= 0),
    lease uuid,
    expires_at timestamptz,
    outcome text NOT NULL CHECK (outcome IN ('running','limited','failed','stored','reused')),
    PRIMARY KEY (document_id, version)
);
CREATE INDEX soorin_soc_embedding_digest ON soorin_soc_embedding_work(kb_id,source_id,digest);

-- Bound post-projection wakeups without scanning completed receipt history.
CREATE INDEX soorin_projection_waiters ON soorin_ingestion_receipts(kb_id,updated_at,id)
    WHERE status='submitted' AND failure_code='soc_materialization_pending';
