# SOC derived records

The [graph construction guide](SOC_GRAPH_CONSTRUCTION_AND_RELATION_SEMANTICS.md#time-and-replay) explains how derived revisions participate in temporal graph reads.

The curated preview and ingest endpoints accept the existing Splunk Alert profile and two additional profiles on authorized Splunk Statements sources. The source bearer and registered KB determine tenant and source scope. The envelope contains only `profile` and `record`. Native validation still enforces checksum v3, temporal bounds and the existing 17 entity and 15 relation types.

| Profile | Source record identity | Graph identity |
|---|---|---|
| `agentic-soc.triage-result.v1` | UUID of the durable SOC decision event | Source-scoped `TriageDecision` with `soc_decision_id` |
| `agentic-soc.case-record.v1` | Case UUID plus zero-based part number | Source-scoped `SOCCase` with `soc_case_id` |

Triage requires decision, alert and run UUIDs, agent, decision time, confidence semantics, confidence on the 0–1 scale, and one of `true_positive`, `benign_true_positive`, `false_positive`, `benign` or `needs_review`. Model version is optional. Durable `HAS_DECISION` links use the same `soc_alert_row_id` authority as the Alert profile. Optional explicit evidence, Case and supersession references are recorded with the existing ontology. Classifications and their scores are attributed assertions.

Case records require Case UUID, revision UUID, creation and revision time, part number and count, total Case and binding Alert counts, and at most 64 distinct member Alert UUIDs per part. Each part uses the same authoritative Case identity. Part source records remain stable across revisions so the native replacement and receipt previous-revision checks apply independently to each part. The producer sends empty retained tail parts when a Case shrinks. Complete coverage across all parts is a producer-side receipt check. Mixed revision visibility and historical retrieval after replacement require a materialization acceptance test.

```mermaid
flowchart LR
  Workspace --> SPL[Authorized Splunk Statements source]
  SPL --> Ingress[Curated preview and ingest]
  Ingress --> Validate[Canonical event and native validation]
  Validate --> Receipt --> Statements --> Graph
  Alert[SecurityAlert] -->|HAS_DECISION| Decision[TriageDecision]
  Alert -->|PART_OF_CASE| Case[SOCCase]
  Decision -->|PART_OF_CASE if recorded| Case
```

The adapter emits bounded literal facts on the derived entity. The native renderer maps these fields into Statements along with canonical relations and provenance. Case titles are bounded and filtered with credential indicators and token-shape checks. The derived profiles omit descriptions, rationale, and findings from Statements and graph storage. Older profile envelopes can still include those fields. Raw logs, prompts, model responses and operational response proposals are excluded. Before a derived receipt binds, native admission checks the exact normalized document checksum and graph readiness. This applies to empty Case tails, whose replacement has no membership edge to check. Receipt status is scoped to one part. Different part documents can become visible independently. SOC records the expected part set and distinguishes bound delivery from a complete graph read.

Source observation time orders revisions and is carried in the Statements document. The recorded_at timestamp on a persisted graph fact represents the graph write. Use both valid time and knowledge time for the pilot. Verify expansion, shrinkage, empty tails, evidence versions, restored historical membership, and scoped hybrid search on a restored or isolated graph before enabling derived Recon.

Run `python3 -m unittest soorin.tests.contracts.test_soc_derived -v` for hermetic adapter qualification.

## Deployment and acceptance boundary

Use the canonical [isolated source deployment](SOURCE_DEPLOYMENT.md) and retain existing KBs, source bindings, scoped credentials, ontology and graph history. No new TKG migration is required for the derived-record feature revision. Upgrade TKG before the paired SOC release; keep derived delivery and Recon context disabled until the existing Alert path is qualified. Validate synthetic triage attribution, Case expansion/shrinkage, exact-version receipt reconciliation, valid-time and knowledge-time reads, and cross-KB denial. Enable a scoped pilot before wider activation. Source-level tests do not establish production materialization or agent quality.
