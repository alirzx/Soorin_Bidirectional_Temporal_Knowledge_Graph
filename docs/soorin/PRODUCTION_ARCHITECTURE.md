# Production architecture

[Unified TKG Access V1](UNIFIED_TKG_ACCESS_V1.md) documents scoped graph readers and the SOC Gateway.

The [graph quality release runbook](SERVER55_GRAPH_QUALITY_RELEASE_RUNBOOK.md) records the app, database, model and bridge boundaries for the future upgrade.

Soorin is an independent Rust API, React UI, PostgreSQL/pgvector database and
persistent file/index service. Agentic_SOC and optional model services are not
startup dependencies. This is an engineering design; deployment acceptance is
pending. See [acceptance evidence](FINAL_ACCEPTANCE_REPORT.md).

```mermaid
flowchart TD
    SOC[Splunk alerts / SOC triage / Case revisions] --> Contract[Versioned curated or canonical contract]
    Contract --> Auth[Source token + administrator tenant binding]
    Auth --> Receipt[Durable native receipt and job]
    Receipt --> Registry[Scoped authority registry / conflicts / aliases]
    Registry --> Statements[Stable Statements document]
    Statements --> Open[Document pipeline / open statements]
    Open --> Alignment[Exact SOC type and phrase alignment]
    Alignment --> Typed[Typed materialization / source evidence]
    Typed --> PG[PostgreSQL bitemporal ledger]
    PG --> Context[Authorized KnowledgeContext v2]
    Context --> Agents[Read-only SOC agents]
    PG --> Search[Hybrid retrieval / authorized reload]
    BM25[Tantivy current lexical index] --> Search
    Vector[pgvector + embedding fingerprint] --> Search
    Search --> Rank[Optional native reranker]
    Rank --> UI[Search UI / grounded consumers]
```

Rust owns authentication, authorization, persistence, jobs, alignment,
materialization, retrieval and model transport. Python owns normalization,
canonical contracts, optional CPU service implementations, clients and evaluation.
PostgreSQL is authoritative; Tantivy is a rebuildable current lexical index.
Historical lexical recall uses PostgreSQL and has different tokenization/ranking.

## Audited runtime paths

| Boundary | Implementation / invariant |
|---|---|
| Normalization | `soorin/adapters/splunk/llm_payload_normalizer.py`; source IDs remain distinct; minimization precedes checksum creation |
| Admission | `api/soc_event_validation.rs`, `api/soc_ingestion.rs`; source bearer token, KB tenant binding, checksum validation before registration |
| Identity | `utopia-store/src/soorin_identity.rs`; KB/tenant/source/type/authority/scope tuple; conflict quarantine, no display-name merging |
| Delivery | Durable receipt/job, per-source expiring lease, Statements through existing document pipeline |
| Alignment | `soc_alignment.rs`, type/phrase handlers and store bindings; exact reviewed vocabulary; human decisions protected by SQL guards |
| Materialization | `materialize.rs`; `typed_fact_sources`, copied evidence/qualifiers, append-oriented fact history |
| Context | `api/soc_knowledge.rs`; tenant/KB authorization, record/world axes, evidence eligibility, bounded SQL and response metadata |
| Vectors | `soorin_embeddings.rs`, pipeline and `llm_util.rs`; fingerprint includes endpoint/model/dimension; writes recheck workspace settings |
| External models | Native LLM client → deployment origin policy → context/encode/provider/decode/cleanup gateway; binary OCR/transcription require trusted local origin |

Graphify's existing index was queried before the audit and its AST-only updater
was inspected and run with a 55-second deadline. The update produced 12,051 nodes,
31,925 edges and 607 communities at the focused hardening code checkpoint. Source inspection and SQL
references resolved missing graph detail; Graphify is not an execution proof or a
runtime dependency. No semantic extraction or model call was requested.

## Operational boundaries

Production Compose requires an explicit Soorin image; the generic upstream
Compose remains a compatibility/development path and is not the Soorin production
entry point. API exposure defaults to host loopback for a TLS reverse proxy.
Database and model networks are internal. The canonical source topology uses a private proxy and isolated embedding, reranker and opt-in NER workers, with independent queues and read-only pinned caches. See [source deployment](SOURCE_DEPLOYMENT.md). Runtime DB identity is distinct from migration identity;
the current application still retains migration credentials for vector-index
DDL. A future external migration runner must account for that dependency.

The Python evaluation stack is deliberately separate from native retrieval;
its scores do not prove native runtime ranking. The legacy Statements client
bypasses native receipt/identity admission and must not share a native source.
`KnowledgeContext` is deterministic graph lookup, not an LLM answer pipeline;
its model provenance explicitly says `usage=none`.

## Focused hardening after 84a92bc

Native relation admission now checks reviewed key/domain/range/evidence; incompatible
older queued events quarantine before side effects. Source updates advance the
source observation clock independently of occurrence time. Provisional v1 keys
retain their compatibility limit behind immutable native KB source bindings.
Tantivy readers use manual reload under the existing writer mutex. See
[Pre-build hardening](PREBUILD_HARDENING_REPORT.md) for selective upstream and UI evidence.

## V1 baseline update

V1 baseline adds a read-only exact authority resolver alongside context, and a local structured preview before native ingestion. Both reuse existing ownership/queue boundaries. Read [baseline trace](V1_BASELINE_HARDENING.md) and [consumer contracts](AGENT_TOOL_CONTRACTS.md). Separate source-bound KBs remain required for distinct native source authorities; no multi-source migration was added.

## Derived knowledge and runtime qualification

The [derived record profiles](SOC_DERIVED_RECORDS_V1.md) reuse native admission, identity and materialization. Receipt binding checks the exact normalized document version. Case parts converge independently; completeness is not an atomic read guarantee. Historical Recon must retain provenance and workspace scope. The next release requires inference qualification for all three isolated model roles and persisted temporal acceptance before activation.

## V2 runtime checkpoint

V2 reuses two application-owned normalizer slots and the existing job infrastructure. Eligible first-version curated documents can append typed facts under the same KB lock as full materialization. Versioned evidence manifests replace generated evidence nodes; the source payload and citations are preserved. Semantic work retains independent budget and readiness. For the next Server 55 window the app alone is rebuilt; PostgreSQL, proxy, embedding and reranker stay in place, NER stays off. Schema 114 and migration 10013 remain unchanged. See [canonical deployment](SOURCE_DEPLOYMENT.md) and [measured V2 qualification](STRUCTURAL_PIPELINE_EFFICIENCY_V2.md).
