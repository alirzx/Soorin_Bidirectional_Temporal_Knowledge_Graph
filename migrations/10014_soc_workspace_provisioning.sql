-- Ownership registered by the dedicated SOC provisioning identity.
CREATE TABLE soorin_workspace_kbs (
    soc_workspace uuid PRIMARY KEY,
    kb_id uuid NOT NULL UNIQUE REFERENCES knowledge_bases(id) ON DELETE RESTRICT,
    active boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX soorin_sources_kb_identity ON sources(kb_id,id);
CREATE TABLE soorin_source_authorities (
    source_id uuid PRIMARY KEY,
    kb_id uuid NOT NULL REFERENCES soorin_workspace_kbs(kb_id),
    source_system text NOT NULL CHECK (source_system IN ('splunk','soc')),
    source_instance text NOT NULL,
    connector_id uuid,
    active boolean NOT NULL DEFAULT true,
    FOREIGN KEY(kb_id,source_id) REFERENCES sources(kb_id,id) ON DELETE RESTRICT,
    UNIQUE(kb_id,source_system,source_instance),
    UNIQUE(connector_id)
);
-- Legacy KBs retain their existing authority. Managed KBs require explicit source authority.
CREATE VIEW soorin_effective_source_authorities AS
SELECT s.id AS source_id,k.kb_id,k.tenant_id,
       COALESCE(a.source_system,k.source_system) AS source_system,
       COALESCE(a.source_instance,k.source_instance) AS source_instance
FROM sources s JOIN soorin_kb_tenants k ON k.kb_id=s.kb_id
LEFT JOIN soorin_source_authorities a ON a.source_id=s.id AND a.kb_id=s.kb_id
LEFT JOIN soorin_workspace_kbs w ON w.kb_id=s.kb_id
WHERE w.kb_id IS NULL OR a.source_id IS NOT NULL;
