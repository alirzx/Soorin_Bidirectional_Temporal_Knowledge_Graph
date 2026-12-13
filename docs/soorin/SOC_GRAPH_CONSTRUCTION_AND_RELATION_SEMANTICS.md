# SOC graph construction and relation semantics

## Source to graph

~~~mermaid
flowchart LR
    SOC["SOC freeze with bound source"] --> API["Token-scoped curated preview or ingest"]
    API --> PY["Python validation and normalization"]
    PY --> RC["PostgreSQL receipt and worker job"]
    RC --> ST["Native Statements entity, statement and name rows"]
    ST --> EX["Deterministic document extraction"]
    EX --> OPEN["Open statements, qualifiers and evidence"]
    OPEN --> ALIGN["Reviewed type and predicate alignment"]
    ALIGN --> TYPED["Typed facts linked to their source statements"]
    OPEN --> READ["Graph reads"]
    TYPED --> READ
    READ --> UI["Graph Workspace, Context and MCP"]
~~~

The source keeps the raw record. Curated TKG stores the bounded canonical event, source digest, permitted source identifiers and field paths, not vendor log bodies. URI user information, query and fragment fields do not become labels or citations. The extractor drops evident secret patterns from names. Raw reads in this protocol derive from the source envelope the producer supplied. A field copied into an enriched section keeps its weaker authority.

## Deterministic extraction

~~~mermaid
flowchart TD
    FIELD["Reviewable original source field"] --> KIND["Classify and validate type"]
    KIND --> ROLE["Assign observed, reported or indicator role"]
    ROLE --> SCOPE["Resolve tenant, source and routing scope"]
    SCOPE --> KEY["Compute canonical key"]
    KEY --> CHOICE["Choose reviewed relation or open predicate"]
    CHOICE --> PROOF["Attach field citation and valid time"]
~~~

1. The authenticated source ID authorizes one Statements source. The KB binding supplies tenant, source system and source instance, and rejects envelope scope conflicts. Classification separately preserves the SOC Alert row, Splunk Notable, event/finding, Detection Rule, investigation run, Case and Report IDs.
2. The primary record is the first available identity in this order: SecurityAlert, SplunkNotable, SecurityEvent, InvestigationRun, SOCCase, Report, DetectionRule. A marked SOC API enrichment may supply the SOC Alert ID if it agrees with the raw envelope. The evidence anchor is the primary Alert or Notable where present. Other primary types retain their own identity, and reviewed predicates must allow their domain.
3. The normalizer reads bounded source wrappers and retains original prefixes such as `raw_record.raw_event.src_endpoint.ip`. Reviewed field names and immediate children select structured observations. Only approved prose fields are scanned for reported mentions. Typed `entities` and `iocs` lists require known kind names. An IP in an IOC is a referenced Indicator and a prose IP is a mention. A qualified Windows principal remains a UserAccount.
4. IP parsing produces normalized numeric spellings. Hostnames and accounts follow their own normalization policies. Network scope uses explicit authorized raw routing fields, never an index name. Some field observations retain their original safe spelling as an alias. Enriched duplicates of raw values are suppressed. Distinct enriched alternatives remain evidence-backed reported facts when they differ from authoritative observations. A disagreement category is carried in the existing warnings.
5. The first structured raw value for each authoritative role is considered before lower-priority copies. The curated extraction ceiling is 32 distinct semantic observations and 16 evidence paths, counting reused observations once and warning about omissions. Explicit authority and event references are still subject to the canonical native and Statements limits. The Python and Rust renderers both use `e/s/n`, a 200-statement/64 KiB transport boundary, and compact field-evidence manifests. The native event limits are enforced separately from transport size.
6. Each accepted entity uses its canonical identity and receives a UUID in the KB. Durable source IDs use the existing authoritative policy. Provisional curated keys use source-scoped v2. Aliases help search and do not establish canonical authority. The Statements resolver uses the durable key and KB scope to resolve the UUID.
7. For a reviewed relation, the identifier is `rel:` plus SHA-256 over `subject_key|relation_type|object_key`. For an open fact it is `fact:` plus SHA-256 over `anchor_key|predicate|object_key`. Repeated direction and object pairs combine evidence IDs. Each field citation is `splunk-field:` plus SHA-256 over the source record ID, a NUL delimiter, and its original path. The whole-source evidence retains the independent original source digest.
8. The renderer preserves source and target order, observed/asserted confidence in qualifiers, valid time and evidence IDs. Materialization keeps the open statement and its document-version evidence. An exact reviewed predicate binding adds a typed fact with a source link. The graph suppresses the parallel open representation when the corresponding typed fact holds at the requested time. Inverse relations may be derived by the reasoner. Ingestion does not emit a second inverse assertion.
9. Receipt admission serializes competing submissions for one source record. A scoped historical source proof can find an exact old curated receipt, while digest changes create a different revision. The worker binds the original receipt to its exact document version after the required typed entities and relations materialize. Open facts appear in graph, detail and context reads through the original statement rather than through unrelated typed predicates.

## Connectivity worked example

~~~mermaid
flowchart LR
    A["Alert 001"] -->|observed_on| H["qa-server-01"]
    B["Alert 002"] -->|observed_on| H
    A -->|originated_from| S["192.0.2.10 in qa-network-a"]
    B -->|originated_from| S
    A -->|destination address| D1["192.0.2.20 in qa-network-a"]
    B -->|destination address| D2["192.0.2.30 in qa-network-a"]
    C["Alert 003"] -->|mentions entity| M["192.0.2.10, record-specific"]
~~~

Alert 001 uses `raw_record.host`, `raw_record.src_ip` and `raw_record.dst_ip`. Alert 002 uses the same fields with its own record proof and a different destination. The linked Host has the same normalized name and source namespace in both Alert records. This is a conservative source-local hostname identity. It makes no claim that another source reporting the same hostname refers to the same asset. Both raw source addresses share the explicit `qa-network-a` scope and one address UUID. The destination facts have their own predicate and target. The text-only mention in Alert 003 cites `raw_record.description` and reaches a different, unscoped provisional identity. PostgreSQL and HTTP checks asserted that the Host and scoped originating address each have exactly two distinct authoritative Alert neighbors. The ingestion path emitted no `had_ip` relation.

~~~mermaid
flowchart LR
    S1["Scoped observation A"] --> V["Same tenant + source + explicit scope + normalized IP"]
    S2["Scoped observation B"] --> V
    U1["Unscoped Alert A"] --> I1["Ambiguous identity scoped to record A"]
    U2["Unscoped Alert B"] --> I2["Ambiguous identity scoped to record B"]
    V --> D["One shared address UUID"]
~~~

The canonical seed is compact sorted JSON with normalized tenant, entity type, source namespace, authority or normalized observed value, normalized scope, and provisional flag. v2 adds its key version to provisional keys only; an unscoped network identity adds the stable source record key. SHA-256 yields `soorin:<type>:<digest>`. Two records may deliberately share a scoped address. An address does not identify a persistent physical asset or a DHCP/NAT mapping. Legacy provisional identities can coexist with v2 pending evidence-based reconciliation.

## Time and replay

~~~mermaid
flowchart LR
    FIRST["Source observation and valid time"] --> RECEIPT["Receipt, canonical bytes and digest"]
    RECEIPT --> VERSION["Document version and materialized fact"]
    VERSION --> CORRECT["Later source revision supersedes knowledge"]
    CORRECT --> HISTORY["Graph as_of rewinds knowledge time"]
    VERSION --> WORLD["Graph at filters valid time"]
    RETRY["Identical source replay"] --> RECEIPT
~~~

Valid time reflects when a fact applies. Knowledge time reflects when a fact was recorded and later invalidated or moved by a merge. Search accepts the existing `as_of` knowledge-time parameter. Overview and Neighborhood accept both `at` and `as_of`. Candidate membership, graph edges, names and aliases use their relevant time predicates. Historical Context deliberately retains its existing UUID and provenance restrictions. Case part updates and changed Triage decisions enter through their own attributed profiles and source clocks.

## Search and workspace

~~~mermaid
flowchart LR
    INPUT["Search in overview or neighborhood"] --> QB["KB-scoped paged entity endpoint"]
    QB --> NF["Known names and eligible structured SOC label facts"]
    NF --> MATCH["Exact match precedes partial match"]
    MATCH --> PAGE["Stable order and offset, retain UUIDs"]
    PAGE --> FOCUS["Open entity UUID and neighborhood"]
    FOCUS --> CANVAS["Display labels, edge direction and loaded Alert counts"]
~~~

Graph reads distinguish presentation labels from the stored canonical identity. The fallback uses available safe name facts or source identifiers. Reviewed Alert, Case and Triage metadata can supply higher-priority labels. Other current kinds use hostname, IP spelling, account, event/rule/technique/incident/run/report/ticket identifiers or names, actual Indicator values and evidence references when available. They use the existing unnamed presentation when an eligible label is absent.

The workspace sends search and paging through the authorized KB endpoint, independent of the loaded canvas. It debounces, cancels stale requests, deduplicates UUIDs, and distinguishes repeated labels with existing disambiguators and a secondary UUID suffix. Exact source ID, normalized IPv6 and literal wildcard searches are supported. Stable offset pages assume stable input data. The valid-time view surfaces acquisition errors and retry, and playback is marked as a preview. The selected entity's relation panel follows the same valid-time control.

The graph's existing degree is a count of fact rows. Loaded connected Alerts count unique Alert UUIDs among loaded edges after time and derived-edge filters, excluding blocked edges. The neighborhood returns up to 300 nodes. Beyond the cap, global search can open omitted entities directly.

## QA and production topology

~~~mermaid
flowchart TD
    Q["Local isolated browser and synthetic HTTP"] --> NA["Native candidate app"]
    NA --> QD["Loopback PostgreSQL 16 plus pgvector"]
    QA2["Independent upgrade fixture"] --> QD2["Separate PostgreSQL, state and app-data directory"]
    P["Future approved Server 55 ingress"] --> AP["Canonical TKG app image"]
    AP --> PD["Preserved PostgreSQL 16 and application data"]
    AP --> PR["Private model proxy"]
    PR --> EM["Embedding"]
    PR --> RR["Reranker"]
    PR --> NR["Optional NER"]
    SOC["Agentic SOC"] -->|existing TKG bridge| AP
~~~

See [the graph quality engineering report](SOC_GRAPH_QUALITY_SEARCH_V1.md), [testing and evaluation](TESTING_AND_EVALUATION.md), and [the preserve-mode deployment runbook](SERVER55_GRAPH_QUALITY_RELEASE_RUNBOOK.md).

## V2 curated projection workflow

```mermaid
flowchart TD
  A[Authorized curated event] --> B[Bounded normalizer]
  B --> C[Durable receipt and occurrence identity]
  C --> D[Versioned chunk and evidence manifest]
  D --> E[Open statements and exact bindings]
  E --> F{Eligible first version and known signatures?}
  F -->|Yes| G[Incremental typed projection]
  F -->|No| H[Full alignment and materialization]
  G --> I[Commit and wake receipt]
  H --> I
  I --> J[Current-version proof and bound receipt]
  D --> K[Independent semantic work]
  K --> L[Scoped vector reuse or inference]
```

Generated field evidence is retained in the manifest, not an independent node. Explicit evidence retains its own identity. Revisions retain their own citation lineage even when a statement is unchanged. The append path uses the KB projection lock and falls back for revisions, rules or unknown bindings. No graph-ready claim is made from admission or an embedding alone. Directional source and destination predicates are independent. See [V2 report](STRUCTURAL_PIPELINE_EFFICIENCY_V2.md).
