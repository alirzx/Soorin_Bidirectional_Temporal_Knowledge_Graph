# Agentic SOC producer follow-up for graph observations

Reference implementation reviewed at `bc12f7c746e8981b78a347aad8f30fb67d9f3b92`. The TKG feature branch consumes the current three profile envelopes. This specification belongs to a separately approved SOC change.

| Required observation | Authoritative producer input | Projection |
| --- | --- | --- |
| Destination address | Original Splunk destination address or reviewed OCSF destination endpoint IP | Emit `dst_ip` or `dst_endpoint.ip` after strict address parsing. |
| Observed Host | Sensor or device explicitly identified as the observed Host in the original event | Emit `host` or `hostname`. Preserve the distinction from endpoints. |
| Source and destination Host | Original source or destination endpoint hostname/FQDN or reviewed vendor aliases mapped to those roles | Emit `src_host` and `dst_host`, or immediate reviewed endpoint hostname fields. |
| Network scope | Original connector routing namespace, VPC, subnet or independently verified location bound to the address | Emit a bounded `network_scope` when shared, or per-field `network_scopes` when source and destination differ. Omit unknown scope. |
| Source provenance | Bound source system and source instance, connector ID, original source record and event IDs, original observation and revision clocks | Preserve the existing envelope identity and timestamps. Do not copy enriched values into raw authority fields. Keep source-document fingerprints and exact field correspondences. |

Use the narrow allowlist in `services/api/app/services/tkg/projection.py::freeze`. Preserve `binding.py` tenant/connector checks, worker receipts and derived Case/Triage payloads. Scope names and titles are bounded and may contain sanitized source descriptions. Exclude credentials, payload bodies, prompt text, unrestricted vendor objects, URL userinfo, and query or cookie contents. An available enrichment can remain in `llm_payload` with reported confidence. Existing projections at the pinned revision supply Alert identity/title, rule and observation IDs, source IPv4/IPv6 where available, and timestamp/revision fields. Producer occurrence-time fallback may come from enrichment and should carry its original attribution.

Add fixture tests for parsed OCSF and Splunk aliases, multi-IP records, distinct source and destination Host, unresolved network scope, conflicting enrichment, source mismatch, duplicate delivery, data minimization, exact projected source fields, and stable trusted timestamps. Run read-only Graph Context and exact source-identifier resolution checks, then ingest into a disposable TKG with both versions of the producer. Keep current profile selectors and response DTOs. Deploy TKG first so its graph roles are recognized; confirm the receipt outbox and reconciler on the approved SOC revision before enabling the additional authoritative fields.

Optional additions include available reviewed Host asset identifiers and documented technique names. Those require separate identity and metadata review before influencing graph consolidation.

## Final release polish compatibility

SOC migration 100 marks new automatic snapshots for the reviewed projection. Existing frozen bytes, unversioned snapshots, dependency repairs and operator backfill use the original projection. The curated profile, normalized source key and v3 checksum format carry forward. Source and destination field scopes come only from explicit reported routing scope fields. The Splunk indexer `host` and the connector-derived OCSF `device.name` are excluded from observed Host selection. Effective time prefers a valid original event clock. Attributed fallbacks preserve the distinction from revision and recording time.

The native extraction regression covers repeat checksums, multivalue addresses, separate network scopes, retained source identity, open relationship predicates and an advancing source revision clock. The production procedure and rollback boundary are in Agentic SOC's `docs/architecture/tkg-server55-release.md`.
