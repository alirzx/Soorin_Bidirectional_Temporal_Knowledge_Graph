# Unified TKG Access V1

Graph Explorer uses the Agentic SOC session and its selected workspace. The SOC API resolves the binding, loads its reader credential and calls TKG. TKG authenticates the reader and checks both its explicit KB scope and the issuing user’s current Viewer access. Standalone TKG keeps its existing login, session cookies, API and UI. Standalone OIDC is a separate optional feature.

## Graph reader access

Issue a TKG PAT using the existing token management API or UI. Select `read` and explicitly select the intended restricted KB. Give the service user Viewer access to that KB. Set an appropriate expiry and store the token in the configured SOC reader secret file `reader/<workspace UUID>/<binding UUID>`. Issue a replacement before expiry, replace the secret file atomically, verify Graph Explorer access, then revoke the old PAT. The gateway rereads the file for every read. TKG checks revocation and expiry during authentication. The SOC browser uses its own session throughout.

Tokens for source ingestion and receipt reconciliation retain their separate roles. The graph reader authorizes the following GET operations on the existing `/api/v1/kbs/{kb}` routes.

| Resource | Suffix |
| --- | --- |
| KB metadata | Empty suffix |
| Ontology | `/ontology` |
| Overview | `/graph/overview` |
| Neighborhood | `/graph/neighborhood` |
| Entity search | `/entities` |
| Entity detail and record history | `/entities/{entity}` and `/entities/{entity}/history` |
| Fact evidence | `/facts/{fact}/evidence` |
| Derived and violation proofs | `/derived/{derived}/proof` and `/violations/{violation}/proof` |

The route schemas and graph limits carry forward. Native session metadata reports the member role and the read PAT reports Viewer. The fact evidence query scopes the fact, chunk and document to the authorized KB. Proof expansion also scopes the premise facts and their evidence. Requests for unavailable evidence return the existing empty collection. Missing proofs keep the existing null envelope.

`at` selects valid time and `as_of` selects knowledge time. Absolute event timestamps enter the existing projection through the time resolver. A curated event that materializes before its source timestamp resolves is recomputed through the regular materialization queue. Explicit human corrections retain precedence.

## Qualification and deployment

The PostgreSQL application regression uses two synthetic KBs. It checks matching native and reader responses, evidence ownership, rejected writes, revocation and expiry. The gateway smoke uses independently bound synthetic CAO and Demo records. Record the two candidate SHAs and effective runtime revisions before approving a release.

Use the current source runner and the existing isolated CPU-model services. The graph-access feature requires rebuilding the TKG app and the affected SOC API and web components. Compatible CPU images and verified read-only caches can be reused. Native browser login remains available at the approved TKG endpoint. Production uses the existing internal `aisoc-tkg` network and `SOORIN_VOLUME_MODE=preserve`. Review the [preserved-state release runbook](SERVER55_GRAPH_QUALITY_RELEASE_RUNBOOK.md) before changing any deployment.

For managed workspaces use the [connector authority and credential contract](AGENTIC_SOC_INTEGRATION_V1.md#managed-workspaces). Legacy KB-wide authority alone cannot authorize arbitrary new sources.
