<div align="center">

<img src="assets/soorinsec-logo2.png" alt="Soorin Security" width="288">

# Soorin Temporal Knowledge Graph

**A temporal, evidence-grounded knowledge layer for security operations and AI agents.**

Connect security alerts, identities, assets, investigations, and evidence in a consistent knowledge graph. Explore what happened, how entities are related, and what was known at any point in time.

[![CI](https://github.com/alirzx/Soorin_Bidirectional_Temporal_Knowledge_Graph/actions/workflows/checks.yml/badge.svg?branch=main)](https://github.com/alirzx/Soorin_Bidirectional_Temporal_Knowledge_Graph/actions/workflows/checks.yml)
[![Apache-2.0](https://img.shields.io/badge/License-Apache--2.0-315a71)](LICENSE)

[**Architecture**](docs/soorin/PRODUCTION_ARCHITECTURE.md) · [**API & ingestion**](docs/soorin/MANUAL_SOC_INGESTION.md) · [**Search & GraphRAG**](docs/soorin/RETRIEVAL_AND_RERANKING.md) · [**Integrations**](docs/soorin/AGENTIC_SOC_INTEGRATION_V1.md) · [**Documentation**](docs/soorin/README.md)

</div>

## Overview

Security knowledge rarely lives in one place. SIEM events, notable alerts, investigation records, infrastructure inventories, and analyst findings contain related facts but use different identifiers, timestamps, and evidence formats.

**Soorin TKG** provides an independent knowledge service for bringing these records together without losing their source authority or history. Its provenance-first design distinguishes an exact identity match from a relevant search result, and an evidence-backed fact from a generated interpretation.

Built on the [Utopia graph foundation](README.upstream.md), Soorin adds SOC-oriented data contracts, a reviewed security ontology, deterministic normalization, durable identity resolution, bitemporal knowledge, and agent-accessible retrieval.

The [V2 qualification report](docs/soorin/STRUCTURAL_PIPELINE_EFFICIENCY_V2.md) records the merged structural efficiency release, measured synthetic workload and remaining qualification gates.

The [graph construction guide](docs/soorin/SOC_GRAPH_CONSTRUCTION_AND_RELATION_SEMANTICS.md) traces original source fields to persisted facts, temporal search, and the Graph Workspace.

## V2 engineering checkpoint

Implementation merged through PR #4 at `228e9a9c`; all seven feature CI jobs passed. The reported Server 55 deployment is still V1. V2 introduces manifest-backed generated evidence, typed destination IP extension, reusable bounded normalization and guarded incremental projection. Existing historical nodes are not destructively rewritten.

| Controlled 16-occurrence comparison | Reproduced V1 | V2 append experiment |
|---|---:|---:|
| Stored entities | 126 | 54 |
| Live directed rows | 240 | 112 |
| Facts including inactive | 647 | 300 |
| Jobs per occurrence | 8.31 | 5.31 |
| Full typed jobs | 20 | 4 |
| SQL calls per occurrence | 857.19 | 511.13 |
| Receipt p95 | 937 ms | 640 ms |

A separate real-model synthetic wave sustained 5,000 arrivals/hour for one hour, verified 5,000 current roots and bound 5,023 receipts, with zero failed or outstanding jobs. Receipt p50/p95/p99 were 494/2,001/6,531 ms. This wave predates the final ledger patch; it is not production acceptance or investigation throughput. The [full qualification report](docs/soorin/STRUCTURAL_PIPELINE_EFFICIENCY_V2.md) records the corpus, measurement boundaries and outstanding gates.

## Core capabilities

| Capability | What it enables |
|---|---|
| **Canonical security identities** | Resolve and link alerts, hosts, IP addresses, users, detections, cases, and other entities through governed source authority rather than name similarity alone. |
| **Temporal knowledge** | Reconstruct valid-time and knowledge-time perspectives across evolving observations, corrections, and investigations. |
| **Evidence-backed relationships** | Preserve typed facts, source-document versions, provenance, and citations for traceable reasoning. |
| **SOC event ingestion** | Preview and ingest supported curated or canonical security records with durable receipts and asynchronous materialization. |
| **Hybrid retrieval** | Combine exact identity resolution, Tantivy BM25, pgvector-based semantic recall, and optional relevance reranking. |
| **Agent and application access** | Expose scoped knowledge through REST APIs, MCP tools, and the React operator interface. |
| **Governed AI assistance** | Use local CPU embedding and reranking services, review-only entity proposals, and explicit privacy controls for external model calls. |

The [SOC ontology](docs/soorin/SOC_ONTOLOGY.md) defines security-focused entity types, relationships, and constraints. Knowledge bases, source bindings, and access controls keep the data lifecycle explicit.

## System architecture

```mermaid
flowchart TB
    subgraph P["01 · Producers"]
        direction LR
        SIEM["Splunk / SIEM alerts"]
        TRI["SOC auto-triage decisions"]
        CASE["Committed Case revisions"]
        CAN["Canonical knowledge events"]
    end
    subgraph A["02 · Governed admission — Rust API + Python adapters"]
        direction LR
        N["Bounded reusable normalizer slots"]
        AUTH["Source authority / tenant / KB scope"]
        Q["Durable receipts and jobs"]
        AUTH --> N --> Q
    end
    subgraph G["03 · Bitemporal knowledge engine"]
        direction LR
        ID["Durable identity and aliases"]
        ST["Versioned Statements"]
        ON["Reviewed SOC ontology"]
        F["Incremental typed projection or full fallback"]
        EV["Versioned evidence manifest / citations"]
        ID --> ST --> F
        ON --> F
        ST --> EV
        EV --> F
    end
    subgraph S["04 · Persistent state"]
        direction LR
        PG[("PostgreSQL · authoritative ledger")]
        V[("pgvector · embedding lineage")]
        L[("Tantivy · rebuildable lexical index")]
    end
    subgraph R["05 · Scoped retrieval"]
        direction LR
        EX["Exact entity resolution"]
        HY["Hybrid recall and reranking"]
        CT["Temporal context and graph evidence"]
    end
    subgraph C["06 · Authorized consumers"]
        direction LR
        REST["REST / MCP"]
        UI["React operator UI"]
        RECON["Agentic SOC · historical Recon"]
        REST --> UI
        REST --> RECON
    end
    SIEM --> N
    TRI --> N
    CASE --> N
    CAN --> AUTH
    Q --> ID
    F --> PG
    EV --> PG
    PG --> V
    PG --> L
    PG --> EX
    PG --> CT
    PG --> HY
    V --> HY
    L --> HY
    EX --> REST
    HY --> REST
    CT --> REST
    classDef producer fill:#eaf3ff,stroke:#3674b5,color:#173a60
    classDef engine fill:#e7f5ee,stroke:#2c8058,color:#164b34
    classDef state fill:#f0ebff,stroke:#7964b3,color:#39275e
    classDef reader fill:#fff3df,stroke:#b98738,color:#604319
    class SIEM,TRI,CASE,CAN producer
    class N,AUTH,Q,ID,ST,ON,F,EV engine
    class PG,V,L state
    class EX,HY,CT,REST,UI,RECON reader
```

PostgreSQL is authoritative for graph history; Tantivy is a rebuildable current lexical index, and pgvector supports semantic recall. Valid time describes the observed world; knowledge time describes when a fact became recorded knowledge. Exact identity uses governed source authority, not vector similarity. Curated SOC admission uses the reviewed ontology (17 entity types and 15 base relation types; an optional reviewed destination extension adds one relation); it does not automatically promote model proposals into trusted identities.

### Runtime and deployment topology

```mermaid
flowchart LR
    SOC["Agentic SOC"] -->|aisoc-tkg| APP
    UI["Authorized browser"] --> APP
    subgraph TKG["Soorin TKG · independent Compose project"]
        APP["Rust API + React UI"]
        DB[("PostgreSQL / pgvector")]
        DATA[("Application data / lexical index")]
        PX["Models proxy · DNS: models"]
        APP --> DB
        APP --> DATA
        APP --> PX
        subgraph CPU["Private model-role network · shared CPU image"]
            E["Embedding · BGE-M3"]
            R["Reranker · BGE v2-M3"]
            N["NER · optional; OFF for Server 55 V2"]
            E --> EC[("Embedding cache")]
            R --> RC[("Reranker cache")]
            N --> NC[("NER cache")]
        end
        PX -->|8080| E
        PX -->|8081| R
        PX -.->|8082| N
    end
    APP -.->|Protected external model path when configured| DLP["Privacy gateway"]
    classDef storage fill:#f0ebff,stroke:#7964b3,color:#39275e
    classDef model fill:#e7f5ee,stroke:#2c8058,color:#164b34
    class DB,DATA,EC,RC,NC storage
    class PX,E,R,N model
```

Each model worker has an independent process, queue, resource budget and read-only pinned cache. The workers reuse one compatible CPU image; the NER profile must be explicitly enabled and qualified. Model readiness is not proof of inference or graph quality. External model use remains subject to deployment privacy policy. Agentic SOC's own DLP integration is separate from the TKG model network.

See [Production Architecture](docs/soorin/PRODUCTION_ARCHITECTURE.md), [Knowledge Architecture](docs/soorin/SOC_KNOWLEDGE_ARCHITECTURE.md), and [Source Deployment](docs/soorin/SOURCE_DEPLOYMENT.md).

## From an alert to grounded knowledge

```mermaid
sequenceDiagram
    autonumber
    participant P as SOC producer
    participant A as Soorin API
    participant J as Knowledge jobs
    participant G as Temporal graph
    participant R as Authorized reader

    P->>A: Preview curated record
    A-->>P: Canonical event and validation
    P->>A: Ingest approved record
    A-->>P: Durable receipt
    A->>J: Queue durable processing
    J->>G: Resolve identities and retain versioned evidence
    alt Known bindings, eligible first version
        J->>G: Incremental typed projection
    else Revision, unknown bindings or rules
        J->>G: Full materialization
    end
    J-->>A: Wake receipt after committed projection
    P->>A: Check receipt status
    A-->>P: Bound or explicit processing state
    Note over J,G: Semantic embedding is independently scheduled
    R->>A: Search, resolve, or request context
    A->>G: Retrieve scoped facts and evidence
    A-->>R: Results with provenance and citations
```

Ingestion is asynchronous: a receipt confirms that a record has been accepted for processing; a **bound** receipt confirms that the expected materialization checks have completed. Search, exact identity resolution, and temporal context serve distinct purposes.

For the complete event envelopes, authentication rules, response schemas, retries, and error handling, consult the [Ingestion Guide](docs/soorin/MANUAL_SOC_INGESTION.md), [Curated HTTP Contract](soorin/contracts/schemas/curated_http_v1.openapi.json), and [Identity Resolution](docs/soorin/ENTITY_RESOLUTION.md).

## Integration surfaces

The following are selected endpoints; paths are relative to `/api/v1`.

| Workflow | Endpoint |
|---|---|
| Preview a curated SOC record | `POST /sources/{source_id}/soc/preview` |
| Submit a curated SOC record | `POST /sources/{source_id}/soc/ingest` |
| Submit a canonical SOC event | `POST /sources/{source_id}/knowledge-events` |
| Check ingestion progress | `GET /kbs/{kb_id}/knowledge/receipts/{receipt_id}` |
| Resolve a source-backed identity | `POST /kbs/{kb_id}/knowledge/resolve` |
| Search indexed knowledge | `POST /kbs/{kb_id}/search` |
| Retrieve graph facts and evidence | `POST /kbs/{kb_id}/knowledge/context` |
| Inspect the knowledge graph | `GET /kbs/{kb_id}/graph/overview` |
| Access knowledge tools | `POST /kbs/{kb_id}/mcp` |

Curated SOC ingestion uses a documented versioned source profile; it is not a generic, schema-free JSON endpoint. Read and write clients use different scoped credentials. Retrieval metadata identifies which lexical, dense, and reranking stages were actually executed.

The optional SOC receipt reconciler polls a payload-free status route with a KB-scoped receipt PAT. Investigation clients continue to use a separate scoped reader PAT. [Agentic_SOC integration](docs/soorin/AGENTIC_SOC_INTEGRATION_V1.md)

Soorin TKG is independently deployable. **Agentic_SOC** and other investigation systems can integrate as event producers and evidence consumers through these interfaces without sharing the graph database directly.

See [Producer Mapping](docs/soorin/PRODUCER_MAPPING_V1_20261115.md), [Agentic_SOC Integration](docs/soorin/AGENTIC_SOC_INTEGRATION_V1.md), [Agent Tool Contracts](docs/soorin/AGENT_TOOL_CONTRACTS.md), and [Retrieval & Reranking](docs/soorin/RETRIEVAL_AND_RERANKING.md).

## SOC derived knowledge

| Versioned curated profile | Purpose |
|---|---|
| `agentic-soc.splunk-curated.v1` | Authoritative source-backed Alert knowledge |
| `agentic-soc.triage-result.v1` | Attributed triage decisions with verdict, score and provenance |
| `agentic-soc.case-record.v1` | Versioned Case membership, including multipart snapshots |

```mermaid
flowchart LR
    A["Committed Alert"] --> O["SOC alert outbox"]
    T["Auto-triage event"] --> D["SOC derived outbox"]
    C["Committed Case snapshot"] --> D
    O --> W["Scoped sync worker"]
    D --> W
    W --> K["TKG admission and materialization"]
    K --> G[("Versioned graph")]
    K --> R["Receipt reconciler"]
    R --> V["SOC coverage"]
    G --> H["Historical Recon"]
    V -.-> H
    H --> P["SOC privacy boundary / agent runtime"]
```

Decisions are attributed claims, not verified ground truth. Full rationale, findings and Case descriptions stay in SOC. Exact-version receipt binding checks the expected normalized document and graph readiness; multipart receipt completeness does not guarantee atomic graph visibility. See [Derived Records V1](docs/soorin/SOC_DERIVED_RECORDS_V1.md) for limits and acceptance requirements.

## Deploy and operate

The repository separates application, model-runtime, and database concerns and provides distinct configurations for development and controlled deployment. Model artifacts, secrets, persistent volumes, and service access are managed outside the source tree.

Build from a reviewed source revision with isolated CPU embedding and reranking. For the next Server 55 release keep NER off and preview scopes empty; preserve its cache. Use preserve mode for existing installations, retain state volumes and caches, reuse compatible model images, and qualify inference before activating new pipelines. [Source deployment and rollback](docs/soorin/SOURCE_DEPLOYMENT.md)

Start with [Local Development](docs/soorin/LOCAL_DEVELOPMENT.md) for an engineering environment or [Deployment & Operations](docs/soorin/PRODUCTION_DEPLOYMENT.md) for the documented deployment, configuration, security, backup, and recovery requirements.

## Documentation

| Topic | Reference |
|---|---|
| **Architecture and design** | [Production Architecture](docs/soorin/PRODUCTION_ARCHITECTURE.md) · [Knowledge Architecture](docs/soorin/SOC_KNOWLEDGE_ARCHITECTURE.md) |
| **Ingestion and API contracts** | [Manual SOC Ingestion](docs/soorin/MANUAL_SOC_INGESTION.md) · [OpenAPI Schema](soorin/contracts/schemas/curated_http_v1.openapi.json) |
| **Identity and temporal semantics** | [Identity Resolution](docs/soorin/ENTITY_RESOLUTION.md) · [Temporal Model](docs/soorin/TEMPORAL_MODEL.md) · [SOC Ontology](docs/soorin/SOC_ONTOLOGY.md) |
| **Search and agent tools** | [Retrieval & Reranking](docs/soorin/RETRIEVAL_AND_RERANKING.md) · [Agent Tool Contracts](docs/soorin/AGENT_TOOL_CONTRACTS.md) |
| **Production** | [Canonical source deployment](docs/soorin/SOURCE_DEPLOYMENT.md) |
| **Integrations** | [Agentic_SOC](docs/soorin/AGENTIC_SOC_INTEGRATION_V1.md) · [Source Mapping](docs/soorin/PRODUCER_MAPPING_V1_20261115.md) · [Derived Records](docs/soorin/SOC_DERIVED_RECORDS_V1.md) |
| **Models, security, and operations** | [Model Configuration](docs/soorin/MODEL_CONFIGURATION.md) · [Security Boundaries](docs/soorin/SECURITY_BOUNDARIES.md) · [Deployment](docs/soorin/PRODUCTION_DEPLOYMENT.md) |
| **Engineering validation** | [Testing & Evaluation](docs/soorin/TESTING_AND_EVALUATION.md) · [Engineering Documentation Index](docs/soorin/README.md) |

## License and acknowledgments

Licensed under [Apache-2.0](LICENSE). Soorin TKG builds on the [Utopia](README.upstream.md) project; the original notices and upstream documentation are preserved.

[Unified TKG Access V1](docs/soorin/UNIFIED_TKG_ACCESS_V1.md) documents scoped graph readers and the SOC Gateway.

See [managed SOC knowledge bases](docs/soorin/AGENTIC_SOC_INTEGRATION_V1.md#managed-workspaces) for optional provisioning.
