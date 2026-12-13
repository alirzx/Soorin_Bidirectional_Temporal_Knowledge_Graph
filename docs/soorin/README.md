# Soorin TKG | Product & Engineering Documentation

[Structural and pipeline efficiency V2](STRUCTURAL_PIPELINE_EFFICIENCY_V2.md) records the merged V2 implementation, measured local 5K workload and outstanding release gates.

[Knowledge efficiency v1](KNOWLEDGE_EFFICIENCY_V1.md) covers app migration 10013, scoped NER previews, embedding budgets, CPU measurements and rollback.

[Unified TKG Access V1](UNIFIED_TKG_ACCESS_V1.md) documents scoped graph readers and the SOC Gateway.

**Soorin Temporal Knowledge Graph** is a standalone, evidence-first, bitemporal knowledge service for security operations. Its API and deployment contracts are implemented; a synthetic Server 55 image/model/ingestion/retrieval E2E has passed, while live agents and production acceptance remain pending. This documentation distinguishes *product capabilities*, *source-level validation*, *runtime acceptance* and *production approval*.

[Product overview](../../README.md) · [Canonical deployment](SOURCE_DEPLOYMENT.md) · [Derived knowledge](SOC_DERIVED_RECORDS_V1.md)

[Graph construction](SOC_GRAPH_CONSTRUCTION_AND_RELATION_SEMANTICS.md) · [Graph quality release runbook](SERVER55_GRAPH_QUALITY_RELEASE_RUNBOOK.md) · [SOC producer follow-up](AGENTIC_SOC_TKG_PRODUCER_FOLLOW_UP.md)

## Documentation map

```mermaid
flowchart TD
    P["Product and architecture"] --> S["SOC contracts and ingestion"]
    P --> G["Identity, ontology and temporal graph"]
    P --> R["Search, GraphRAG and agent integration"]
    S --> V["Evidence and runtime acceptance"]
    G --> V
    R --> V
    V --> O["Production operations and release gates"]
```

| Audience / purpose | Start here |
|---|---|
| Product stakeholders and architects | [Product README](../../README.md) · [Production architecture](PRODUCTION_ARCHITECTURE.md) · [Knowledge architecture](SOC_KNOWLEDGE_ARCHITECTURE.md) |
| SOC integration developers | [Versioned producer mapping](PRODUCER_MAPPING_V1_20261115.md) · [Agentic_SOC integration](AGENTIC_SOC_INTEGRATION_V1.md) · [Curated and canonical ingestion](MANUAL_SOC_INGESTION.md) · [Derived profiles](SOC_DERIVED_RECORDS_V1.md) · [Curated HTTP OpenAPI](../../soorin/contracts/schemas/curated_http_v1.openapi.json) |
| Graph and data-model engineers | [Reviewed SOC ontology](SOC_ONTOLOGY.md) · [Identity and authority](ENTITY_RESOLUTION.md) · [Bitemporal semantics](TEMPORAL_MODEL.md) · [Source-level call paths](CONTINUATION_ARCHITECTURE.md) |
| Search and AI engineers | [Hybrid retrieval and GraphRAG](RETRIEVAL_AND_RERANKING.md) · [Agent tools](AGENT_TOOL_CONTRACTS.md) · [Model configuration](MODEL_CONFIGURATION.md) · [Model artifact lifecycle](MODEL_ARTIFACT_MANAGEMENT.md) · [Review-only cybersecurity NER](CPU_CYBER_NER.md) |
| Security and privacy reviewers | [Security boundaries](SECURITY_BOUNDARIES.md) · [Outbound privacy controls](OUTBOUND_PRIVACY.md) · [Agent compatibility](FUTURE_AGENT_COMPATIBILITY.md) |
| QA on an existing Workspace and KB | [Existing-KB login, synthetic fixtures and E2E runbook](EXISTING_KB_LOCAL_QA.md) |
| QA and SRE operators | [Canonical source deployment](SOURCE_DEPLOYMENT.md) · [Production operations](PRODUCTION_DEPLOYMENT.md) · [Local development](LOCAL_DEVELOPMENT.md) · [Testing and evaluation](TESTING_AND_EVALUATION.md) |
| Engineering reviewers | [Final source report](FINAL_SOURCE_HARDENING_20261115.md) · [Earlier continuation report](CONTINUATION_HARDENING_REPORT.md) · [19-task acceptance matrix](CONTINUATION_TASK_MATRIX.md) · [Build handoff](BUILD_AND_TEST_HANDOFF.md) · [Engineering gap register](ENGINEERING_GAP_REGISTER.md) |

## Data lifecycle and verification

```mermaid
flowchart LR
    A["Authenticated source"] --> B["Canonical event / receipt"]
    B --> C["Deferred job / identity"]
    C --> D["Extraction and typed materialization"]
    D --> E["Versioned evidence"]
    E --> F["Exact lookup, hybrid search and temporal context"]
    F --> G["UI, REST, MCP and agents"]
```

A valid receipt confirms **admission**, not completion. A `bound` receipt requires the expected typed entities, current-document-version evidence and authority links. Exact identity lookup uses source authority; similarity never automatically merges identities. Hybrid search may operate lexical-only when dense inference is unavailable, so verify retrieval metadata rather than inferring model execution from returned results.

The [native curated HTTP profile](MANUAL_SOC_INGESTION.md) supports the reviewed Splunk Alert, attributed TriageDecision and versioned Case profiles, not arbitrary vendor or batch input. Agentic_SOC remains a separate service and the producer source repository remains independently versioned.

## Release qualification

| Gate | State at the V2 merge checkpoint |
|---|---|
| Source contracts and CI | PR #4 merged at 228e9a9c; seven CI jobs passed on 6ea8f9ff; qualify the final reviewed revision |
| Server 55 topology | Existing app, PostgreSQL, proxy, isolated embedding and reranker; NER remains disabled |
| Derived knowledge | Source contracts implemented; persisted exact-version receipts, Case convergence and live Recon remain acceptance gates |
| Model quality | Local pinned-model 5K completed; final post-patch load and legacy reranker timeout remain open |
| Production | Preserve both existing KBs, source bindings, credentials, data volumes, caches and rollback images; no production sign-off implied |

For a fresh disposable lab, use new state volumes and verified ownership guards. For an existing installation, use preserve mode and matched backup/restore checks.

## Historical records and upstream heritage

The [earlier final acceptance](FINAL_ACCEPTANCE_REPORT.md), [pre-build hardening report](PREBUILD_HARDENING_REPORT.md), [Sprint 1 implementation](SPRINT1_IMPLEMENTATION_REPORT.md), [foundation gap review](SOC_FOUNDATION_GAP_ANALYSIS.md), [capability matrix](UTOPIA_CAPABILITY_MATRIX.md) and [baseline hardening](V1_BASELINE_HARDENING.md) are preserved as **historical checkpoints**. They do not override current source or qualify the newest image.

The project retains [upstream reconciliation notes](upstream-sync.md), [upstream documentation](../../README.upstream.md) and the bundled [Apache-2.0 license](../../LICENSE).

Never commit secrets, real SOC payloads, model weights, databases or Graphify caches. Keep schema/checksum compatibility, tenant source bindings, evidence histories and applied migration bytes intact.
