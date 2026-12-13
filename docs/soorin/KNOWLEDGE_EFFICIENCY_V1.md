# SOC knowledge efficiency v1

This is a local qualification of the TKG app against SOC 743f49310ebc98cae8339930b69ccb5edbf00faf, starting from TKG 3c601da9936c1d25288205a4e31fbed49103b751. The release unit is the reviewed TKG tree containing this document and migration 10013. Record the canonical merge SHA in the deployment manifest when building. No production data, deployment, backlog replay, domain changes or model downloads were involved.

## Sources and execution

* SOC connectors normalize observations for ingest. Kafka raw_events and fusion feed alert persistence. The alert trigger and enabled workspace binding freeze the outbox projection. In services/api/app/services/tkg/worker.py, deliver claims one due tkg_alert_deliveries row under SKIP LOCKED, sends preview and ingest on a reused client, and rechecks the lease and binding. Default six attempts, 60 s lease, 15 s HTTP timeout. Receipt ID and state survive worker restart. Reconciliation in reconcile.py claims bounded waves, uses status-only reads, preserves retryable vs terminal outcomes and backs off. Tests cover sync, outbox, recovery, derived records and graph access. No connector fleet or live Kafka throughput was exercised.
* In crates/utopia-server/src/api, soc_curated::normalize checks the source push token and soorin_kb_tenants before launching the bounded HTTP adapter. soorin/ops/http_adapter.py and preview.py use the Splunk normalizer, deterministic identity and native validation. The explicit NER preview runs separately. The ingest endpoint never requests NER.
* soc_ingestion::admit verifies scope, source proof and checksum. Receipt and parent job are durable together. Same source, source_key and checksum converge. Historical ambiguous projections stop admission. The jobs owner claims due work with SKIP LOCKED and serializes source delivery. process uses a two-minute source lease and 90 s handler timeout. process_locked retains revision and quarantine checks. pending → registered records authority and aliases. Parse the two clocks once and deduplicate only exact alias repeats within one registration. submitted delivers the rendered contract via sources_routes::handle_statements_push. Rendering is shared with the proof. A failed child retains its existing recovery classification.
* process_document writes one complete statement chunk per occurrence version and indexes the original via Tantivy. The ready transition enqueues extract_document and, when configured, soc_reembed_document in one transaction. Extraction uses the pushed contract, authority branch and evidence. resolve_time retains temporal interpretation. align_types → align_phrases uses the installed exact vocabulary cached from the reviewed file. Unknown terms remain open. Human decisions survive. Both time resolution and phrase alignment may enqueue materialize_typed. Only queued duplicates coalesce. A newer snapshot can still require a successor while one is running.
* The claim selector now excludes a second running typed projection for the same KB. Other KBs and inference tasks retain independent capacity. A successful projection signals up to 32 oldest submitted dependency waiters using the existing race-safe soorin_wake_receipt function and a partial index. Failed jobs stay failed. A missed hint still has the timer. The parent checks document currency before costly identity lookups and rechecks SHA, status and graph completion in the final bound update. Every reviewed edge still needs current evidence. No wakeup certifies readiness.
* soc_ingestion::readiness passes the reader and authority checks, including ambiguity, before skipping document work on non-bound probes. document_proof shares one SQL snapshot for the receipt version, current document, optional work and chunks with diagnostics. Nonempty current vectors must all have positive norm, the configured dimension when specified, and the same current endpoint/model/dimension fingerprint. A stale, missing or zero vector cannot pass. Graph readiness remains independent. Identity resolution precedes this snapshot and must still be rechecked before action. services/agents/app/coordinator/readiness.py subjects, observe, validate and decide preserve bounded reassessment and workspace fairness. Worker and coordinator lease ownership, DLP, Graph Gateway, recon tools and payload contracts are unchanged.

## Embedding accounting

The scope is statement keys under statements:soorin-soc-v2:. extraction_open::run_open formerly embedded canonical handles before a deterministic branch and ran embed_pending_names over unrelated outstanding names in the KB. Both are bypassed here. The optional approximate name channel for generic open documents remains. New SOC-only names may have less approximate coverage there. Exact authority, aliases, evidence and lexical lookup remain available.

soc_embedding::projection implements soc-lean-v1. The input retains typed labels, direction, role literals and aliases. It excludes transport IDs, metadata envelopes, clocks, hashes and evidence manifests. It prioritizes links, emits the alert title once and limits the UTF-8 input to 512 bytes. Long labels and lower-priority fields can be omitted from this approximate channel. One input fits one worker item. No source body or historical vector changes. A different payload can share a vector only when the projected input and the complete reuse scope agree. The original source SHA and document version stay distinct.

Migration 10013 adds a document/version ledger. Its primary key survives worker, model and chunk changes for that version. The content digest covers the profile, workspace, KB, source, tenant binding, provider identity and exact input. Only pinned BGE-M3 can reuse a live 1024-dimensional vector. No raw text or second vector cache is persisted. Reuse copies into the destination chunk so existing retrieval joins and temporal history still work. Superseded, deleted, zero and stale candidates are excluded. Deleting a document cascades its ledger. Repeated content saves compute, while each occurrence still consumes vector space.

A short transaction locks the digest and reserves an attempt plus up to 12 s before queue admission. Less than 100 ms remaining prevents dispatch. Competing work defers for 3 s. Inference holds no database connection. A 20 s lease token fences completion in the vector write transaction. The current version and settings must still match. Completed requests refund unused milliseconds. Cancellation, client timeout or worker loss retains the reservation. A disconnected CPU operation can finish later. These limits bound admissions and charged client time across attempts, not physical CPU runtime or elapsed age including retry delays. One request per attempt, no optional name calls. Exhaustion leaves a terminal optional job and limited diagnostics. Backfill excludes exhausted limited rows until policy allows continuation. It never flips the graph state or fabricates a vector.

Other model callers remain independent. pipeline::embed_pending and embed_each handle generic documents and memory, ontology_index and mapping_index maintain shared vocabulary and mapping vectors, phrase_alignment has a non-SOC approximate path, and retrieval, agent tools and settings probes are query or operator costs. An incompletely installed ontology can take generic alignment paths. Preflight the complete vocabulary. Worker Engine.infer retains request-local deduplication, batch size 4, max 16 inputs, 512-token truncation and the existing queue gate. Increasing batch size cannot remove the single worker's serialization. No provider, GPU or model revision changes.

## Ontology inventory

The source is soorin/ontology/soc_ontology_v1.yaml. Counts below are occurrences in the 16 rendered contracts before and after, including repeated endpoints. They do not measure unique persistent nodes. The Splunk adapter, native event contract and soc_derived supply the fields listed. A zero is insufficient justification to remove a class. CORE marks high-value pivots when present. CONDITIONAL requires supporting observations. REFERENCE retains shared identities under existing scopes. DERIVED stays behind the derived lane. No historical type is deprecated. Generic domain, file and process indicators remain Indicator observations. Severity, confidence, port, protocol and status remain properties. No identity collapse or new inverse generation.

For each entity, one occurrence can require canonical resolution, type interpretation, names and authority observations. Repeated keys can share an entity. All use entities_kb_idx and scoped identity keys. Relations cost a statement plus qualifiers, evidence and any typed materialization. Indexed paths include facts_live_subject_idx, facts_live_object_idx, facts_live_time_idx, facts_recorded_idx and soorin_fact_evidence_record_time. Identity pivots serve resolve and neighbor reads, reference rows support rule and taxonomy context, and evidence rows anchor citations and timeline reads. Each observation retains source valid time and transaction history. The relation policy column names the producer's evidence requirement.

|Entity|Policy|Field or identity and use|Occurrences|
|---|---|---|---:|
|host|CORE|Splunk host or asset ID, hostname is only an alias|12|
|ip_address|CORE|src_ip or dest_ip with network and time scope|32|
|network|CONDITIONAL|source-reported network scope|0|
|user_account|CORE|user and account authority within directory|12|
|security_event|CORE|event or finding identifier, source occurrence|0|
|security_alert|CORE|alert_row_id under soc_alert_row_id, revision history|16|
|splunk_notable|CONDITIONAL|Splunk notable ID at rule firing|0|
|detection_rule|REFERENCE|rule identifier and version, configuration time|0|
|mitre_technique|REFERENCE|reported technique ID, taxonomy context|0|
|indicator|CONDITIONAL|URL, domain, process, path or hash and its observed type|0|
|incident|CONDITIONAL|source incident ID and correlation state|0|
|soc_case|CORE|case ID, case record revisions|0|
|investigation_run|CONDITIONAL|investigation run ID, immutable run|0|
|triage_decision|DERIVED|soc_decision_id and recorded decision|0|
|report|DERIVED|source report identifier and issue time|0|
|ticket|CONDITIONAL|external ticket identifier and workflow status|0|
|evidence_reference|CORE|evidence_id scoped by tenant, system and instance|72|

|Relation|Policy|From → to|Cardinality and time|Evidence|Occurrences|
|---|---|---|---|---|---:|
|observed_on|CORE|security_event, security_alert, splunk_notable → host|many_to_many, event|source_observed|12|
|host_observed|CONDITIONAL|host → security_event, security_alert, splunk_notable|many_to_many, event|source_observed|0|
|originated_from|CORE|security_event, security_alert, splunk_notable → ip_address, network|many_to_many, event|source_observed|16|
|involves_user|CORE|security_event, security_alert, splunk_notable, incident, soc_case → user_account|many_to_many, event|source_observed_or_asserted|12|
|detected_by|REFERENCE|security_alert, splunk_notable → detection_rule|many_to_one_at_time, event|source_identifier_required|0|
|triggered|CONDITIONAL|detection_rule → security_alert, splunk_notable|one_to_many, event|source_identifier_required|0|
|correlated_with|CONDITIONAL|security_event, security_alert, splunk_notable, incident → security_event, security_alert, splunk_notable, incident|many_to_many, state|asserted_or_inferred|0|
|mapped_to_technique|REFERENCE|security_event, security_alert, splunk_notable, detection_rule → mitre_technique|many_to_many, state|reported_mapping|0|
|supported_by|CORE|security_event, security_alert, splunk_notable, triage_decision, report, soc_case, incident → security_event, evidence_reference|many_to_many, state|evidence_reference_required|72|
|part_of_case|CORE|security_alert, splunk_notable, incident, investigation_run, triage_decision, report → soc_case|many_to_one_at_time, state|source_or_analyst_asserted|0|
|has_decision|DERIVED|security_alert, soc_case → triage_decision|one_to_many, state|decision_provenance_required|0|
|has_report|DERIVED|soc_case, investigation_run → report|one_to_many, state|source_identifier_required|0|
|tracked_by_ticket|CONDITIONAL|soc_case, incident, security_alert → ticket|many_to_many, state|source_identifier_required|0|
|had_ip|CONDITIONAL|host → ip_address|many_to_many_over_time, state|source_observed|0|
|supersedes|CONDITIONAL|security_alert, detection_rule, triage_decision, report → security_alert, detection_rule, triage_decision, report|many_to_one, event|explicit_only|0|

The open phrase "destination address" occurred 16 times. It retains its direction and evidence outside the reviewed 15. The other scalar statements were evidence metadata (72) and checksum, source record, attributes and evidence manifest (16 each). The input totaled 144 named references and 132 directed statements across the corpus, plus 136 scalar statements. Reducing EvidenceReference nodes would change provenance and historical lookup. No stored node or edge pruning was justified by these samples. Lean pruning concerns optional model work and repeated aliases only.

## Reproduction and evidence

Use an isolated PG16/pgvector database with a loopback URL, two Cargo build jobs and disposable test users. This run used 12 logical host CPUs, 14 GiB RAM, native debug-profile Rust with debug symbols disabled, a 2 CPU / 2 GiB tmpfs database and cached offline dependencies. The native app shared host resources. Docker workers had no network and used read-only verified model caches. The CPU image was soorin-v5-models:1d1774f8f4a3d262ceb2aee36acccad3eedd6e0e. The 16 synthetic rows have four recurring shapes, shared hosts and accounts, distinct endpoints, long titles, seven unique semantic inputs and nine repeated meanings. The contract test also covers independent revision, alias change, replay ambiguity, quarantine, repair, leases, stale model, zero vectors, timeout and concurrent repair. Use synthetic data exclusively. Trace export contains model inputs and must stay outside the repository.

```sh
export UTOPIA_MODEL_TEST_MODE=1 UTOPIA_TEST_REQUIRE_DB=1 CARGO_BUILD_JOBS=2
# Set UTOPIA_DATABASE_URL to the disposable test database only.
cargo run --locked -p utopia-store --example migrate
cargo run --locked -p utopia-store --example migrate
cargo fmt --all --check
cargo clippy --locked -p utopia-server -p utopia-llm -p utopia-store --all-targets -- -D warnings
cargo test --locked -p utopia-server -p utopia-llm -p utopia-store -- --test-threads=1
# Run these individually in an otherwise idle QA database.
cargo test --locked -p utopia-store busy_defers_without_retaining_connections -- --ignored --test-threads=1
cargo test --locked -p utopia-store --test human_phrase_materialization_delivery -- --ignored --skip crash_child --test-threads=1
python -m pytest -q soorin/tests soorin/e2e/test_reliability_5k_http.py soorin/e2e/test_soc_production_reliability.py -rs
mkdir -p /tmp/ke1
python3 -m soorin.ops.efficiency_qa corpus --count 16 >/tmp/ke1/rows
export AISOC_TKG_TEST_CURATED_CORPUS=/tmp/ke1/rows
SOORIN_QA_TRACE=1 SOORIN_QA_SYNTHETIC_REQUESTS=/tmp/ke1/lean.json AISOC_TKG_TEST_MATERIALIZE_LIMIT=16 cargo test --locked -p utopia-server receipt_replay_materialization -- --nocapture
# Point to another migrated empty 127.0.0.1 database named soorin_efficiency_qa.
SOORIN_QA_PER_HOUR=5000 cargo test --locked -p utopia-server efficiency_queue_replay -- --ignored --nocapture
# Inside the CPU image with /model and /ner pinned and read-only.
python -m soorin.ops.efficiency_qa embedding
python -m soorin.ops.efficiency_qa ner
python -m soorin.ops.efficiency_cost /fixture.json
python -m soorin.ops.efficiency_cost /before.json /after.json
```

For the control, use 3c601da with only the trace block from soc_runtime_tests and the QA generator, omitting the new builtin assertions. Keep the same pinned model name and 1024-dimensional wiremock responses. Capture control.json for /before.json and lean.json for /after.json. The cost replay used a raw control trace expanded into 16,000-character windows, checked equal batch by batch to control.json. Ranking uses the pinned trace and fixed fixture order only. Test mode is for synthetic mock servers and must stay unset in deployment.

### Phase benchmark

Direct router calls with real PostgreSQL, lexical index, application handlers and mock embedding. The harness advances dependencies explicitly and performs diagnostics, two exact replays, resolve and context. This isolates stages from scheduler waits. The two runs preceded the queue changes. All 16 receipts bound, all 16 contexts had facts, and both replays retained the receipt. For the trace rows below the order is mean / median / nearest-rank p95. With n=16, nearest-rank p99 and max equal p95. The test's legacy ingest quantiles use upper median and floor-index p95 instead.

|Metric|Control|Lean|
|---|---:|---:|
|Elapsed seconds|16.171|14.326|
|Completions divided by elapsed hours|3,562|4,021|
|Ingest p50 / p95 ms|139 / 153|117 / 138|
|Prepare including diagnostics ms|133 / 133 / 162|157 / 154 / 203|
|Extraction ms|347 / 367 / 388|267 / 264 / 330|
|Through graph binding ms|897 / 915 / 987|791 / 807 / 889|
|Optional dispatch ms|57 / 57 / 68|62 / 59 / 84|
|Through vector write ms|956 / 974 / 1,039|854 / 866 / 973|
|Context p50 / p95 ms|34 / 44|34 / 38|
|Model requests per row|3.88 / 4 / 5|0.44 / 0 / 1|
|Model items per row|29.06 / 29 / 45|0.44 / 0 / 1|
|Submitted characters per row|17,268 / 18,696 / 19,146|120 / 0 / 431|
|Direct document and parent jobs per row|5|5|
|Document versions / chunks / vectors per occurrence|1 / 1 / 1|1 / 1 / 1|
|Final fixture KB entities / facts including setup|139 / 706|139 / 706|
|Source chunk bytes|246,798|246,798|
|Automatic NER calls|0|0|

Elapsed figures include overlapping cumulative observations. Do not add them. The initial name sweep included preexisting test names. Host contention varied and mock dispatch became slower with ledger writes. Relative latency changes from one run have high uncertainty. There was no measured reduction in persisted graph volume. Total WAL, physical storage growth, per-alert SQL write counts and process-wide CPU were not collected.

### Worker and queue

Open schedule with due times fixed from the start, preserving lateness. Direct serial B01..B04 had 2 / 3 / 8 / 16 admissions at 100 / 1000 / 3000 / 5000 per hour. Durations were 36.87 / 7.77 / 9.27 / 13.17 s. Maximum late starts were 0.79 / 1.29 / 1.98 / 1591.59 ms. Completed counts equaled admissions. Short waves start with an immediate row, so completions divided by duration are biased upward. A burst of 16 is covered above. No sustained soak or production capacity claim.

The separate queue test runs jobs::run_worker with two slots, dispatch, a real PG owner and mock embeddings. It samples outstanding receipts at admissions, drains queued and running jobs, then checks the 16 scoped readiness responses. It omits production periodic tasks and the top-level model failure wrapper. Each row below uses the lean model policy and a fresh queue at 5,000/h. Control here means before scheduler fixes, distinct from the original embedding control.

|Queue variant|Bound p50 / p95 ms|Max pending at admissions|Jobs / handler calls|Typed jobs|Drain total s|
|---|---:|---:|---:|---:|---:|
|Existing scheduler|16,532 / 17,264|16|118 / 153|5|27.87|
|Wake only|4,344 / 8,944|14|118 / 155|5|21.85|
|Wake plus same-KB exclusion|371 / 559|1|146 / 178|33|11.50|
|Final with concurrent builds|1,921 / 9,635|6|123 / 161|18|20.49|
|Final isolated|602 / 778|2|132 / 165|19|11.73|

The earlier date pass and align_phrases could independently schedule a typed scan while its predecessor ran. For an earlier running SOC date job in the same KB, leave the queued projection available for coalescing for up to one second. Later arrivals do not extend the guard. This reduced typed executions from 33 to 19 in these runs. The original queue had fewer executions because busy retries held work for 10 s. The final tradeoff is more total jobs than that slow control. Projection waiters avoid the 15 s receipt polling penalty. Actual throughput still depends on host headroom.

Final isolated job means in ms and handler calls were soc_ingest 42.55 × 49 (33 deferrals), process_document 107.31 × 16, extract_document 244.69 × 16, resolve_time 51.75 × 16, align_types 13.62 × 16, align_phrases 15.50 × 16, materialize_typed 75.79 × 19, soc_reembed_document 61.81 × 16, build_vector_index 6 × 1. Zero failed or outstanding jobs, seven mock requests, nine live scoped reuses, 16 bound, 16 vectors, p99 binding 811 ms, and 3,056 bytes in ledger rows before indexes. This short run completed about 4,909 per elapsed hour. No synthetic traffic was sent to production.

### Real CPU inference and quality

Verified offline BAAI/bge-m3@5617a9f61b028005a4858fdac845db406aefb181, 2 CPUs, 3 GiB, two model threads. Cold load 10.26 s. The Engine microbenchmark covered 1/2/4/8/16, duplicates, long inputs and one/two clients. 56 calls, 264 items, 212 computed, 134.33 inference seconds, 2,132,480 KiB peak RSS. Two sequential short inputs took 0.378 s and two long inputs took 3.351 s. The dedicated trace replay measured the following independently of queue time.

|Metric|Control|Lean|
|---|---:|---:|
|Name calls / items / inference s|46 / 437 / 70.38|0 / 0 / 0|
|Document calls / windows / inference s|16 / 28 / 48.57|7 / 7 / 2.48|
|Tokenized inputs after worker cap|30,559|519|
|Worker inference s per admitted row|7.434|0.155|
|Process CPU s including load and token counting|242.45|13.18|
|Peak RSS KiB|2,064,184|1,897,984|
|Exact cosine top-1 hits|5/7|7/7|
|Mean recall at four|0.643|1.000|

Ranking queries target the long title, source IP, shared host and four distinct hosts. This small, in-distribution probe is separate from application search. No estimates of natural-language precision, reranker accuracy or analyst outcomes. Actual CPU model replay and the queue test were separate experiments. Never combine them into a throughput claim.

Verified bnsapa/cybersecurity-ner@1ad52f1a7686a58da2a427c0706d8b868df47181, 0.5 CPU, 1 GiB, one model thread. Load 11.29 s. Twelve calls, 9.58 inference seconds and 618,828 KiB peak RSS. Two short samples took 0.323 wall and 0.179 CPU seconds, with two candidate spans per sample. Two long stress samples took 3.04 wall and 1.53 CPU seconds with three spans each. No trusted entity or relationship additions. Long inputs exceed the preview policy. These counts do not measure NER accuracy.

The exact claim SQL with one background and two heavy slots took 1.913 ms planning and 0.338 ms execution in a rolled-back EXPLAIN ANALYZE on the drained 132-job fixture. No JIT was observed. This is an idle poll measurement only.

## Deployment and configuration

Build the app only from the accepted TKG commit. Pin SOORIN_MODEL_BUILD_REVISION to the already qualified image commit. Check the image digest, both pinned caches, private proxy origins, DB backups and independent owner/runtime roles. Run source_deploy.py config and preflight with the intended environment and preserve mode, then build-app. Use the existing CPU worker image. No model build, SOC API, agents, web, sync or reconcile rebuild is required. Existing sync and reconcile settings remain valid.

|App variable|Default|Type and limits|Meaning|
|---|---|---|---|
|SOORIN_SOC_EMBED_ATTEMPTS|4|integer 1–16|Durable one-item dispatches per version, covering original, provider retry and up to two repairs|
|SOORIN_SOC_EMBED_WALL_MS|30000|integer 1–120000 ms|Cumulative queue plus client time. Below 100 ms disables new calls. Two full 12 s timeouts can leave 6 s for recovery|
|SOORIN_SOC_NER_PREVIEW_SCOPES|[]|JSON list of triples of canonical UUID strings in workspace, KB, source order|Exact grants for requested reviews only|

Use these values initially in QA and in a monitored canary. Four attempts are a recovery allowance, not a measured optimum. A 12 s call accommodates the existing six-second worker wait and the observed short inference costs with margin. Values are parsed at app startup and validated by source preflight. Invalid values stop startup. Recreate the app after changes. Repeating an alert, changing models or recreating a job never resets the allowance. For controlled repair, review the limited count, increase policy within bounds if approved, restart the app and submit a bounded workspace backfill. Verify actual vector coverage separately from queued counts. The budget counts work since this migration, without retrospective charging. Model revisions must have distinct configured identities.

SOORIN_ENABLE_NER controls deployment and origin trust only. Capability ships in the app. Actual requests require a source-authorized POST to the existing SOC preview with X-Soorin-Ner-Review set to 1, an exact grant, the optional private worker and a supported curated record. Automatic ingestion stays off. At most one eligible top-level message, description or summary of 16–384 ASCII bytes with three words is used. ASCII length bounds WordPiece input below the model limit. One concurrent review, one call, three seconds, no internal retries. Oversized responses over 32 candidates are rejected. Only exact spans labeled INDICATOR, MALWARE or VULNERABILITY scoring at least 0.8 can propose an Indicator. Suppress authoritative values and aliases, deduplicate case-insensitively and return up to eight review-only candidates. No relationship writes. Distinguish disabled, not_authorized, ineligible, unavailable, busy, invalid_response, no_candidates and review_only. Explicitly repeated previews are new requests. Protect this optional endpoint with existing ingress rate controls. Worker outages do not block admission.

The single SOC delivery worker sleeps 1/rate after each completed submission. At its default 1, even zero-cost processing cannot reach 5,000/h. Enabled reconciliation defaults to 30 rows, concurrency 1, then 30 seconds of sleep. Its theoretical ceiling is 3,600 checks/h before service time and repeated polls. These are configuration limits, not live observations. For a separate QA wave, try AISOC_TKG_WORKER_RATE=3 and AISOC_TKG_RECONCILE_INTERVAL_SECONDS=5 with batch 30 and concurrency 2 using the existing Compose override. Recreate those two workers only when changing their configuration. Monitor retries, fairness, receipt age and DB contention. Do not silently enable reconciliation or change production rates.

1. Before deployment verify the full vocabulary, scoped authority fixtures, migration ledger and model identity. Drain intake and stop the previous queue owner. Apply 10013 once as owner and verify read/write grants and both new indexes. Deploy the app, then verify private health and worker readiness.
2. Submit isolated synthetic canaries covering duplicate, changed revision, wrong workspace, shared meaning, optional outage and typed conflict. Verify one durable receipt per version, source clocks, lookup, evidence, current graph and independent vector coverage. Observe limiting and approved backfill. Check the SOC readiness gate, query citations and reassessment before enabling further traffic.
3. Stop on unexplained loss, cross-scope visibility, stale completion, typed proof regression or rising backlog. Disable grants first. Keep receipts, vectors and ledger. Older embedded SQLx migration lists can reject an unknown migration. Prefer a forward fix or previous code built with the additive schema retained. A snapshot restore requires a coordinated write freeze and reconciliation of later writes. Never delete ledger rows to reset budgets.
4. Production sign-off still requires sustained open-loop mixed-workspace testing with actual HTTP workers, private DLP path, genuine SOC outbox and coordinator traffic, reranking, storage and WAL monitoring, plus authenticated UI and analyst review of retrieval and evidence quality.

## Verification ledger

Graphify guided navigation and the AST refresh completed. Cargo.toml yielded no graph nodes and tree_sitter_sql was absent, so migration and SQL review used source and PostgreSQL directly. Specialized Rust, ontology and PostgreSQL skills were unavailable. Reproduction used the installed branch, graph and reproducibility workflows, native Cargo and Python, read-only model caches and bounded Docker QA.

* E00 TESTED. Both main baselines agreed with origin and personal. The organizational TKG remote has only main. The upstream contribution guide describes a different repository with dev. Upstream was left untouched.
* E01, E02, E03, E04, E05 BENCHMARKED. Observations above include job amplification, authority and statement inventory, queue contention, directed input, cache, timeouts and model cost. Per-stage transaction accounting outside the harness remains unmeasured.
* E05-NER TESTED. Real CPU calls, scope matrix, mocked worker outage and preview contracts passed. No live product activation.
* E06 NO_CHANGE_REQUIRED for code. Use existing rate controls. E07 and E08 TESTED with scoped readiness, isolation, recovery, coordinator and Graph Explorer suites. E09 BENCHMARKED locally. Mode D exercised real integration contracts with test doubles and disposable SQL. It was not a simultaneous live two-service load test.
* E10 IMPLEMENTED. E11 is gated on review and the canonical PR checks. The merge record and post-merge refs are external to this immutable tree.

SOC commands used the API and agents Python 3.12 environments in their respective service directories, a separate local database migrated by python -m app.scripts.run_migrations, and TKG_TEST_CHECKOUT, TKG_DERIVED_TEST_CHECKOUT and test DSNs pointing to local fixtures. API python -m pytest -q tests/api/v1/test_tkg*.py -rs passed 118. Agents python -m pytest -q tests/test_coordinator.py tests/test_triage_lease.py tests/test_tkg_workspace_recon.py -rs passed 68. Root python -m pytest -q tests/test_tkg_receipt_latency.py passed 4. In apps/web, node_modules/.bin/vitest run src/components/graph src/lib/graph*.test.ts --maxWorkers=2 passed 58 across five files. TKG Python passed 262 plus 109 subtests. No frontend assets changed.

During qualification, two notification tests received unrelated events when the queue benchmark shared their database. Isolate notification-sensitive tests and run serially. The first contract environment lacked jsonschema. The agents environment included it. An intermediate wakeup test assumed that an already-resolvable fixture would still be deferred after extraction. The scoped check now runs while its document is actually pending. Live OCR and external HTTPS probes remain intentionally excluded. The crash-child entry is launched only by its parent test.
