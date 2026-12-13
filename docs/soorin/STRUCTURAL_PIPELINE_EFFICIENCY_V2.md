# Structural and pipeline efficiency V2

## Current state

Merged engineering release based on TKG f15ee2dbfdf7bdcd083be994e0bf4a9aee438345, SOC 743f49310ebc98cae8339930b69ccb5edbf00faf and Privacy Gateway 226af03eda940a624b33e2ab722536fe9b90d9f5. The last reported server TKG revision is V1. PR #4 merged at `228e9a9c95c20c092523e772a7f6e00a1122f67f`; feature head `6ea8f9ffdd429721eee5eff2d27c5325c77ce32d` passed all seven CI jobs in run 49152176438. No V2 server deployment or production acceptance is implied. See [ADR 0067](../decisions/0067-soc-projection.md) and [the historical V1 report](KNOWLEDGE_EFFICIENCY_V1.md).

## Technical knowledge

### Source audit

| ID and priority | Source and observation | Change, compatibility and verification |
|---|---|---|
| A01 P1 measured | TKG api/soc_curated.rs normalize and soorin/ops/http_adapter.py started a new interpreter for every preview and ingest. Local medians on 16 rows were 65.6 ms per process invocation and 0.97 ms for normalization in one interpreter. | Two app-owned slots. Retain original byte validation, duplicate rejection, server-supplied scope and ten-second timeout. The command-line mode still accepts one request. Worker protocol tests send two scopes and invalid input. |
| A02 P1 overhead | TKG api/soc_ingestion.rs render duplicated each evidence object in a manifest, a node and metadata. The 16-row control had 72 generated identities. | Manifest profile, exact field IDs, legacy proof and no destructive conversion. Compare stored citation IDs with each chunk's own manifest. |
| A03 P0 confirmed | TKG utopia-store/src/materialize.rs skipped existing typed sources after an unchanged edge gained version 2 evidence. The first mixed HTTP pilot retained one pending revision. | Reconcile missing evidence after retirement under the existing lock. The repeated database test checks one citation after two passes. The repaired pilot verified 17 receipts and 16 roots. |
| A04 P1 overhead | TKG extraction_open.rs, time_resolution.rs and soc_alignment.rs submitted KB-wide type and phrase work for each alert. Signature queries aggregate examples and quotes. | Check document coverage against live endpoint types and bindings, preserve person decisions, append eligible statements during resolve_time and retain durable rebuild delivery. |
| A05 P1 confirmed | TKG soc_embedding.rs run_with_limits refunded the outer timeout success on a provider failure. A synthetic 429 left only 3 ms charged. | Flatten the provider result first. Retain the reservation on error, disconnection, timeout and abandoned lease. The regression checks 12,000 ms on an immediate error. Charged wall time is a policy limit. CPU must be measured independently. |
| A06 P1 risk | TKG api/soc_ner.rs candidates accepted arbitrary substrings and selected alphabetically. The pinned service emits values without offsets. | Require identifier boundaries and exact optional offsets, emit a half-open byte span relative to trimmed input when unique, return null on ambiguity and prefer higher confidence. Only preview can invoke NER. |
| A07 P1 risk | TKG api/soc_knowledge.rs resolve and api/soc_ingestion.rs readiness verify scope, candidate ambiguity, current version, checksum and vector validity. | Keep these checks on every probe. Share the parsed reviewed vocabulary. Typed coverage stays unknown. Test revoked access, supersession, partial semantic coverage and missing evidence separately. |
| A08 P1 risk | TKG reranker.rs apply_config takes at most 16 authorized candidates by default, batches eight and bounds provider and overall waits at 18 and 30 seconds. | Preserve explicit fallback reporting and historical filtering. Use exact resolution for authority tuples. Never promote a ranked hit to an identity. |
| A09 P1 unchanged | SOC services/api/app/services/tkg/{projection,worker,reconcile,graph_gateway}.py and services/agents/app/coordinator/{readiness,runtime}.py separate delivery, observation and dispatch. | Preserve frozen payloads, workspace tokens, leases and independent lanes. Worker rate defaults to 1, reconcile interval to 30 seconds, batch to 30 and concurrency to 1. Values 3, 5, 30 and 2 are unqualified candidates. |
| A10 P0 unchanged | SOC integrations/tkg/{tools,recon}.py, prompts/recon, prompt_registry.py and DLP admission distinguish exact evidence from candidates. | No prompt, tool, lockfile, Gateway, identity, decryption or egress change. SOC API, coordinator and Graph Explorer regression suites remain separate from HTTP load. |

### Ontology decisions

The numbers below describe a synthetic fixture only. Keys with zero observations remain supported. Node counts are distinct stored identities. Edge counts are physical rows by layer. All unchanged types retain V1 scope, source provenance and temporal semantics. No entity is merged by name.

| Keys | Class and authority | Cost and reader consequence |
|---|---|---|
| security_alert, security_event, splunk_notable | CORE occurrence, CONDITIONAL event and notable when separately supplied | 16 alert roots. In the mixed pilot, three event and one notable nodes remained distinct. Context and case links retain those identifiers. |
| host, ip_address, user_account | CORE observations with scope and authority | 5 hosts, 32 IPs, one user in both controls. Missing network authority cannot justify global address reuse. |
| network | CONDITIONAL identity, PROPERTY for a plain network scope | No scope-only node in either control. Keep address history with the typed address. |
| detection_rule, mitre_technique | SHARED_REFERENCE within the authorized identity namespace | Preserve version and reported fire-time mapping. The small control has neither. Never substitute the current rule. |
| indicator | CONDITIONAL validated observation | Retain normalized domains, hashes and URLs when supported. Proposals stay outside authoritative traversal. |
| incident, soc_case | CONDITIONAL source lifecycle records | Case membership is an independent pivot. A synthetic case was present in the mixed pilot. |
| investigation_run, triage_decision, report, ticket | CONDITIONAL existing artifacts, DERIVED conclusions | SOC retains workflow authority. One run in the mixed pilot. No placeholder lifecycle objects. |
| evidence_reference | EVIDENCE_ATTACHMENT for generated field support, CORE for explicit evidence, LEGACY for historical synthetic nodes | 72 generated nodes avoided. Existing independent objects retain graph links and citations. |
| observed_on, originated_from, involves_user | CORE directed observations | 12, 16 and 12 open edges, respectively, plus the same typed counts in both runs. |
| destination_address | CONDITIONAL reviewed IP destination | 16 open edges retained, 16 typed edges added with the extension. Source and destination host, reported and unspecified phrases stay distinct and open. |
| host_observed, triggered | COMPUTED_INVERSE of observed_on and detected_by where declared | No redundant reverse rows in the fixture. Preserve inverse traversal. |
| detected_by, mapped_to_technique, correlated_with | CONDITIONAL source-reported associations | Keep independent rule and technique references. Correlation grants no identity authority. |
| supported_by | EVIDENCE_ATTACHMENT for generated support, CONDITIONAL for explicit relationships | Avoided 72 open and 72 typed edges. Three explicit event supports remained in the mixed pilot. |
| part_of_case, has_decision, has_report, tracked_by_ticket, had_ip, supersedes | CONDITIONAL membership, lifecycle or source history | Preserve dates, provenance and explicit supersession. Do not infer ownership transitions from repeated observations. |
| known_as, aliases, source identifiers | PROPERTY with scope, visibility and historical identity | 268 to 124 known_as facts. Only aliases of generated evidence nodes disappear. |
| has evidence metadata, has evidence manifest | REMOVE redundant per-field copy, EVIDENCE_ATTACHMENT on the anchor | 72 metadata rows avoided. All 16 manifests retained. Citation anti-join found zero missing references in control and candidate. |
| has structured attributes, has source record id, has content checksum | PROPERTY on the source occurrence | 16 of each retained. Preserve qualifiers, event time, recording time, confidence and source fields. |
| Other open predicates, inferred statements and implication sources | CONDITIONAL observations or DERIVED inferences | Keep unknown words open for review. Rule-bearing KBs take full materialization. |

### Processing and recovery

1. The source bearer and KB binding authorize each preview and ingest separately. The adapter receives the original JSON string, framed by an outer JSON line. No client-supplied preview is accepted as proof. Cancellation or an invalid frame discards that process. No response cache crosses scopes.
2. Admission validates the source checksum, registers identity and durable receipt work. A source lease fences soc_ingest. Predecessors must complete before replacement. The parent can defer for a busy source, predecessor, document repair or projection. A receipt ID alone grants no readiness.
3. process_document persists a versioned chunk and indexes lexical text. extract_document resolves exact canonical identities and writes open facts and field citations. Generic extraction keeps its existing jobs. Curated names still have zero semantic calls.
4. resolve_time uses the existing date interpreter. It checks bindings even on retry with no dates. A KB advisory transaction lock serializes projection. New signatures use the reviewed vocabulary and durable full materialization. Known signatures can append only the current document's previously unprojected statements. Changes, previous evidence and rules take the rebuild path. Both paths publish after commit and wake up to 32 ordered waiters. Missed notifications retain a bounded timer.
5. The parent verifies every reviewed edge against the current document and version before binding. Readiness rechecks authorization, live identity and proof. Optional soc_reembed_document and build_vector_index retain independent delivery. Reuse requires compatible source, KB, fingerprint and live version. One vector per chunk preserves deletion and historical search.
6. Exact resolution and context use scoped graph readers. Hybrid retrieval uses lexical and eligible dense results, reciprocal rank fusion and optional reranking after candidate authorization. A ranked candidate alone cannot support a factual citation. SOC independently reconciles the receipt and revalidates readiness before dispatch.

## Performance knowledge

Synthetic controls used PostgreSQL 16 with pgvector, two database CPUs, 2304 MiB limit, a fresh queue database per run, two worker slots and the same 16 scheduled records at 720 ms spacing. Corpus SHA-256 was 7014c48083a9440f10be384619d1965b77183438a451304e65c455a80be33975. Preselected receipt p95 tolerance was +10% relative to the reproduced control. Correctness requires no unexplained loss or scope violation. These single runs include host variability and provide no confidence interval.

| Metric | Historical pre-V1 | Historical V1 | Reproduced V1 | V2 append experiment |
|---|---:|---:|---:|---:|
| Queue entities | unknown | unknown | 126 | 54 |
| Live directed rows | unknown | unknown | 240 | 112 |
| Facts including inactive | unknown | unknown | 647 | 300 |
| Chunk bytes | 246798 | 246798 | 246798 | 130038 |
| Jobs per occurrence | 7.375 | 8.25 | 8.3125 | 5.3125 |
| Handler executions per occurrence | 9.56 | 10.31 | 10.8125 | 7.3125 |
| Deferrals per occurrence | unknown | 2.0625 | 2.5 | 2 |
| Full typed jobs | 5 | 19 | 20 | 4 |
| SQL calls per occurrence | unknown | unknown | 857.19 | 511.13 |
| Top-level DML calls per occurrence | unknown | unknown | 405.50 | 223.31 |
| Attributed WAL bytes per occurrence | unknown | unknown | 292130 | 157383 |
| Selected graph storage bytes per occurrence | unknown | unknown | 162304 | 88064 |
| Receipt p50 / p95 / p99 ms | 16532 / 17264 / unknown | 602 / 778 / unknown | 787 / 937 / 1044 | 451 / 640 / 660 |
| Drain from start, seconds | 27.87 | 11.734 | 11.733 | 11.438 |
| Embedding requests | 62 | 7 | 7 | 7 |
| Name items | 437 | 0 | 0 | 0 |
| Current vectors | unknown | 16 | 16 | 16 |

The append experiment predates the subsequent revision citation repair. Full typed jobs exclude inline projection work. Both queue controls bound 16 receipts with nine reuses and zero failed or outstanding jobs. The DML count uses pg_stat_statements queries beginning with INSERT, UPDATE or DELETE and excludes writes hidden inside functions or CTEs. WAL is the sum attributed by that extension in the isolated database. Physical totals include heap, indexes and other forks for entities, facts, fact_evidence, typed_fact_sources and statement_qualifiers, including empty-page overhead. They are allocated footprint divided by 16. The vector column used 65,600 bytes in each control.

The separate handler fixture includes setup records and manually advances jobs. Reproduced V1 ended at 139 entities and 706 facts, versus 63 and 341 before the append change. Elapsed times were 31.37 and 8.67 seconds. Ingest p95 was 138 and 18 ms. These measurements overlap and must not be added. The captured semantic requests matched byte-for-byte. The isolated pinned V1 replay used 519 tokens, 3.034 seconds of inference, 15.495 process CPU seconds and 1,895,168 KiB peak RSS. See the [historical registry](KNOWLEDGE_EFFICIENCY_V1.md) for prior measurements.

The labeled NER pilot used the pinned English model at half a CPU and 1 GiB. Ten of twelve descriptions were eligible. The initial result had zero true positives, two false positives, seven misses, no duplicate proposals and a negative-example false positive rate of 1/3. Precision, recall and F1 were zero. A narrow regex control found four of seven labeled strings with zero false positives. Cold load was 12.99 seconds and median inference was 118 ms. Review only. Do not interpret this small set as population accuracy.

## Engineering workflows

### Local reproduction

Use a fresh disposable PostgreSQL 16 cluster with pgvector and pg_stat_statements preloaded. Limit Cargo to two jobs. Use distinct empty databases for notification-sensitive tests and load, and disable concurrent compilation during timing. Run the V1 commands in [the control report](KNOWLEDGE_EFFICIENCY_V1.md) on the base commit and candidate. For SQL accounting, reset statistics only in a dedicated throwaway cluster before the timed wave. Read pg_stat_statements filtered by dbid and pg_stat_user_tables after drain.

Use the deterministic mixed generator with seed 23517, and reserve seed 86023 for held-out queries. The 5,000-row file hash was 9650da54cbbcaa70d5f0b4fbd5981804103ba8e1a384e1c22a869525a7cc3ff2. The generator provides explicit source and destination expectations, rich records, repeated semantics, missing fields, two scopes, replay and revision instructions.

```bash
python3 -m soorin.ops.pipeline_corpus /tmp/mixed-v2.jsonl --count 5000
# Point UTOPIA_DATABASE_URL at an empty loopback database named soorin_pipeline_qa.
cargo run --locked -p utopia-store --example migrate
export SOORIN_QA_BINDINGS=$(python3 -c 'import json,uuid;print(json.dumps([[str(uuid.uuid4()) for _ in range(3)] for i in range(2)]))')
export SOORIN_QA_PER_HOUR=5000 SOORIN_QA_COUNT=16
# Mock diagnostic only
SOORIN_QA_PROVIDER=mock UTOPIA_MODEL_TEST_MODE=1 cargo test --locked -p utopia-server structural_pipeline_http -- --ignored --nocapture
```

For real-model QA use another fresh database with the same test name. Start the existing pinned offline CPU services on loopback ports 58460, 58461 and 58462 respectively. Verify /ready identity, revision and artifact hashes before the run. The embedding base includes /v1. Reranking and NER use the origin directly. Use read-only caches, two CPU threads for embedding and reranking and one for NER. CPU limits were 2, 1.5 and 0.5 respectively. Memory limits were 3, 3 and 1 GiB. Never copy these synthetic bindings to a deployment.

```bash
unset UTOPIA_MODEL_TEST_MODE
export UTOPIA_MODEL_TRUSTED_ORIGINS=http://127.0.0.1:58460,http://127.0.0.1:58461,http://127.0.0.1:58462
export SOORIN_SOC_NER_PREVIEW_SCOPES="$SOORIN_QA_BINDINGS"
SOORIN_QA_PROVIDER=pinned SOORIN_QA_COUNT=5000 cargo test --locked -p utopia-server structural_pipeline_http -- --ignored --nocapture
```

The test owns a four-slot native worker and an ephemeral HTTP listener. It issues separate credentials for two scopes. The local Python driver submits every 720 ms and schedules replays and revisions as extra requests. The driver checks the reader denial, current roots, receipt scope and both readiness signals after the arrival window. QA_STATE reports bound receipts including revisions and current vectors excluding superseded versions. The driver stops on persistent low memory, admission saturation or bad responses. The queue guard stops on failures, quarantines, over 64 unbound receipts, over 192 active jobs or the oldest unbound age exceeding 90 seconds. Preserve logs, inspect pending work and use a new disposable database for every retry.

Timing outside this harness uses SOC scripts/tkg_receipt_latency.py. Keep occurrence and receipt IDs, synchronized wall times, monotonic in-process durations and reassessments separate. The standalone test cannot infer captured_at, persisted_at, outbox_created_at, requested_at, evaluated_at, picked_at, observed_at, dispatched_at, finished_at or child execution times. Leave missing observations unknown.

## Operational knowledge

### Selective build manifest for a future authorized server window

The V2 implementation merge is recorded above. Pin the final reviewed source SHA on the designated server remote before building. Stay on schema 114 with 10013 as the latest migration. No migration, ownership change or runtime grant expansion is required. Leave SOC on its independently verified revision. Check the actual deployed privacy gateway revision separately.

| Service | Action on approval | Reason |
|---|---|---|
| TKG application | BUILD_REQUIRED | Rust server, store, ontology include and Python adapter must ship together |
| TKG PostgreSQL | UNCHANGED | Preserve volumes, owner, restricted role, grants and ledger |
| Embedding and reranker workers | UNCHANGED | Reuse qualified CPU image and verified caches |
| NER worker | DISABLED | Preserve cache and implementation; no activation in this release |
| Model proxy | UNCHANGED | Preserve existing embedding/reranker topology |
| SOC API, Agents, Web, Sync and Reconcile | UNCHANGED | No coordinated image change or new producer contract |
| SOC Fusion, Connectors, Ingest, Correlation and Realtime | UNCHANGED | No transport change |
| Privacy Gateway | UNCHANGED | Keep encryption, scoped aliases, fail-closed admission and existing TLS |

No new production variables. Keep `SOORIN_ENABLE_NER=off` and `SOORIN_SOC_NER_PREVIEW_SCOPES=[]`. Retain four embedding attempts and a 30,000 ms budget unless separately qualified. NER QA settings are not deployment settings. Preserve the existing model revision and cache mounts.

1. Verify the approved SHA, image labels, existing compose project, network names, model revisions and free capacity. Keep aisoc-tkg and aisoc-privacy intact. Quiesce delivery, preserve outbox offsets, back up database, application files and private configuration, and rehearse a restore.
2. Follow [the source deployment runbook](SOURCE_DEPLOYMENT.md) with the inventory-confirmed project, preserve mode and existing SOORIN_MODEL_BUILD_REVISION. Run config, build-app, images and preflight with the source runner. Verify both enabled model caches offline; retain the disabled NER cache.
3. Preview the create-only ontology importer with --destination-v2 on the intended KB. Inspect all additions and conflicts before an authorized --apply. Existing installations without this extension retain open destination facts. Do not remove historical nodes. No bulk rewrite or compaction is part of this candidate.
4. Use `run up --app-only` for unchanged topology. Check health, restricted access, three normalizer profiles and scope denial. Verify duplicate/revised admissions, scoped readiness, current and historical citations, directional IP pivots and semantic fallback before resuming the outbox. Confirm NER is disabled.
5. The remaining server test must follow a real authorized connector through persistence, outbox, reconciliation, independent coordinator lanes and an authenticated investigation. Verify privacy failure, fair scheduling, case history, evidence-linked report, optional enrichment outage, recovery and Graph Explorer. Measure admissions and completed investigations separately.
6. On failure suspend delivery and preserve all evidence. Before compact writes, revert the app and profile to verified image IDs. After writes use a compatible forward fix or coordinated restore and reconciliation. Older code cannot validate compact hashes. Never reset a budget ledger or remove a volume to force readiness.

## Recorded sustained 5K result and outstanding gates

The local pinned-model HTTP wave completed before the final superseded-reservation patch. Its 5,000 scheduled occurrences arrived in 3,600.000 s, with 50 exact replays and 23 revisions. Root verification finished at 3,695.911 s (includes verification, not just queue drain). All 5,000 current roots verified, 5,023 receipts bound, 5,000 current vectors, zero bad receipts, pending receipts, active or failed jobs. Receipt p50/p95/p99/max: 494.262/2001.397/6531.051/14678.786 ms. Sampled maxima: 14 pending receipts, 41 active jobs, 13.25 s oldest pending. 25 searches completed and 100 NER reviews ran in QA.

| Accounting | Observed value |
|---|---:|
| Total completed jobs | 25614 |
| Handler calls / deferrals | 36180 / 10555 |
| Full typed materializations | 498 |
| Jobs / distinct occurrence | 5.1228 |
| Handler calls / distinct occurrence | 7.236 |
| Current reused / stored vectors | 1774 / 3226 |
| SQL calls / DML calls | 2680580 / 1152724 |
| Attributed WAL bytes | 1184286774 |
| Database allocated size | 420 MB |
| Current source text / vector bytes | 44487181 / 20500000 |

These totals include revisions, reads and verification. They are not isolated ingestion costs. The 16-row paired mock comparison above is the controlled cost comparison; do not infer production throughput or full investigation capacity from either experiment. The 5K dataset and harness are reproducible through the commands above; no raw organizational data is included.

The 12-query ranking pilot recorded Recall@4 1.0 in both modes, MRR 0.9167 to 1.0 and nDCG 0.9385 to 1.0. Batch 8/window 48 took 16.155 s; batch 16/window 48 took 19.247 s. The separate legacy cpu_rerank_benchmark timed out with a 55 s client limit; retain this as a failed quality gate, not evidence that the new ranking pilot failed. NER stays off in production.

The historical 5K ledger retained 11 superseded running reservations with zero live leases and no published stale vectors. The subsequent patch closes a version-changed reservation while preserving its charge; CI passed, but a fresh integrated run of the final code remains unverified. Do not modify the historical QA database to manufacture a pass. Local Python tests reported 264 passed plus 109 subtests; SOC regressions reported 248 passed. The Mode D SOC HTTP harness exists but its completion is unconfirmed. Full product connector-to-investigation, DLP, Graph Explorer, historical coverage and final-candidate load acceptance remain open. Preserve /tmp/ke2 and private archived evidence outside Git. See [testing](TESTING_AND_EVALUATION.md) for reproduction and the [source deployment runbook](SOURCE_DEPLOYMENT.md) for cutover.
