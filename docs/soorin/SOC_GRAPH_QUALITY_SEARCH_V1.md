# Soorin TKG graph quality recovery

[Unified TKG Access V1](UNIFIED_TKG_ACCESS_V1.md) documents scoped graph readers and the SOC Gateway.

The release closure reproduced the three historical graph citation and MCP label regressions on PostgreSQL at `1666e3b`. Correction `a4ac861` restores safe ordinary names for existing canonical-only entities at the requested knowledge time. Once name history exists, historical reads use the recorded facts and their merge ownership. An internal SOC key still needs a trusted label. The three original tests and all ten database naming tests passed locally after the correction. See [native setup](LOCAL_DEVELOPMENT.md) and [preserve-mode deployment](SERVER55_GRAPH_QUALITY_RELEASE_RUNBOOK.md). Earlier qualification dispositions below refer to their original checkpoints.


## Recovery and handoff

The interrupted checkout at `/tmp/tkg-gq-work` and its toolchain and test logs were absent. The persistent TKG feature branch still pointed to `0886afdd1651ea5fb4eeaa25adc058edb6a93f3d`. No patch files or in-flight test processes were recoverable. The prior execution notes guided reconstruction of the Python extraction and normalization, Rust admission and retrieval, frontend, synthetic evaluation, and snapshot audit. The executable implementation and regressions now live in the persistent TKG checkout on `feat/soc-graph-quality-search-v1`.

The old UserAccount failure did not reproduce on the original baseline. The new targeted regression traces the fixture's qualified `E2E\analyst` from `llm_payload.alert_fields.user` through canonical identity, an asserted `INVOLVES_USER` relation, Statements declaration, field citation, and budget validation. The Python-to-Rust test checks the same producer path and its field evidence in the native renderer. A later full-suite failure identified a 66,958-byte Statements payload against the 65,536-byte limit. Compact field manifests restored the budget while retaining citation IDs and exact paths.

The feature branch contains separate checkpoints for source observations, receipt compatibility, graph reads, web search, snapshot audit, evaluation, and qualification. Use `git log --oneline 0886afd..HEAD` and `git diff --name-status 0886afd..HEAD` for the exact commits and paths. No workflow triggers, deployment manifests, migrations, production volumes, or Agentic SOC files were changed.

<details>
<summary>Changed files</summary>

~~~text
crates/utopia-server/src/api/soc_curated.rs
crates/utopia-server/src/api/soc_ingestion.rs
crates/utopia-server/src/api/soc_runtime_tests.rs
crates/utopia-store/src/graph.rs
crates/utopia-store/src/names.rs
crates/utopia-store/src/record_axis.rs
crates/utopia-store/tests/store/a_name_is_a_fact.rs
docs/soorin/AGENTIC_SOC_INTEGRATION_V1.md
docs/soorin/SOC_GRAPH_QUALITY_SEARCH_V1.md
soorin/adapters/splunk/llm_payload_normalizer.py
soorin/adapters/utopia/statements_adapter.py
soorin/contracts/storage_policy.py
soorin/evaluation/graph_quality_datasets.py
soorin/evaluation/graph_snapshot_audit.py
soorin/extraction/deterministic.py
soorin/extraction/soc_entities.py
soorin/identity/canonical_keys.py
soorin/tests/evaluation/test_e2e_validation.py
soorin/tests/evaluation/test_graph_quality_datasets.py
soorin/tests/evaluation/test_graph_snapshot_audit.py
soorin/tests/extraction/test_splunk_normalizer.py
web/src/api.ts
web/src/i18n/en.ts
web/src/i18n/zh.ts
web/src/pages/EntityHistory.tsx
web/src/pages/Graph.test.ts
web/src/pages/Graph.tsx
web/src/pages/graphEntitySearch.ts
~~~

</details>

## Source and ontology

| Input | Graph projection |
| --- | --- |
| Raw structured source address | Reviewed `ORIGINATED_FROM` for supported record kinds |
| Raw structured destination address | Open `destination address` fact |
| Raw observed host | Reviewed `OBSERVED_ON` for supported record kinds |
| Raw source or destination host | Distinct open `source host` or `destination host` fact |
| Enriched direction without a raw observation | Asserted open `reported source address`, `reported destination address`, `reported source host` or `reported destination host` |
| Generic IP, IP in prose, IP or hash in a reviewed IOC container | `unspecified address`, `mentions entity` or `references indicator` |
| Structured user and MITRE technique | Reviewed relationship where the domain permits it. Enriched user and technique claims carry asserted confidence |
| Explicit rule, notable, event, Case or ticket identifier | Existing reviewed relation where its domain and range permit it. The field citation is attached when present |

The reviewed ontology still contains the original relation types. Open statements retain evidence and validity times. They require a separate ontology review before they can be treated as typed predicates. The normalizer makes no Host-to-IP ownership inference or artificial inverse. A role can have multiple supporting paths, and an identical address can play two distinct roles in one record. When raw and enriched values conflict for a source role, the raw observation wins and the record carries a category warning. Source occurrence, source revision, delivery, and knowledge times remain separate.

Provisional identity v2 is opt-in for the curated extractor. It includes tenant, source system and source instance. Explicit routing scope distinguishes IP observations within a source. Scope spelling is normalized before entity grouping and key generation so equivalent spellings preserve both roles under one identity. Missing scope puts an address in an ambiguous, record-specific identity, stable across revisions and replay of that record. Scoped addresses can join across records that have the same supplied scope and source. An IP identity carries no claim of persistent Host identity, ownership, DHCP assignment, or NAT correspondence. Authoritative keys and existing resolution defaults are preserved. Pre-upgrade provisional keys can coexist with new keys pending audited reconciliation.

The authenticated curated route can reuse a previous receipt using the original Splunk digest, source, KB, event key, profile, source revision, and acceptance-run boundary. Exact canonical matches take precedence. Ambiguous source-proof matches fail closed. Native canonical-event callers retain canonical checksum admission. The historical receipt payload and exact document-version reconciliation paths stay intact. The compatibility path relies on original record-proof evidence present in the stored payload.

## Graph naming and navigation

The graph projects bounded source titles and names through the existing `name` field. It prefers reviewed source metadata for Alert, Case and Triage Decision labels and time-visible names for address, Host, user, MITRE technique, rule, ticket, and other kinds. A verified identifier may remain the available public label when a descriptive name is absent. Evidence IDs identify evidence and the UI presents the type or unnamed fallback for reserved internal keys. A real hash indicator remains displayable. Labels never become authoritative identifiers.

Name lookup uses the KB, record-time name facts, and historical ownership when `as_of` is supplied. The search contract exposes the record axis. A world-time-only filter belongs to the graph endpoints that already accept `at`. The frontend keeps the time scrubber's all-time data and queries a separate valid-time graph snapshot. Historical related labels use the history event's record time. Unavailable historical labels use the unnamed fallback.

Search works from both the overview and focused neighborhoods. It uses existing `limit` and `offset`, literal management of SQL LIKE characters, exact-first ranking, normalized IPv6/UUID input, stable tie-breaking, and UUID deduplication between pages. Searches and graph results are keyed by KB. Selecting a result changes the focus and selection to its UUID, including when it lies outside the loaded neighborhood. The two-hop traversal returns up to 300 nodes using visible distinct neighbors. The UI shows the number of loaded connected Alerts by UUID separately from the existing fact degree, with a message at the neighborhood limit.

## Defect resolution

| Defect | Root cause, implementation and files | Regression and actual status | Limitation |
| --- | --- | --- | --- |
| BUG-01 | The resolver stores a durable key in `entities.canonical_name`. `names.rs` and `graph.rs` resolve presentation values at read time. | Rust formatting, check and targeted name/search compilation passed. PARTIAL. | PostgreSQL name projection awaits execution. |
| BUG-02 | Canvas and result components rendered `name` verbatim. `Graph.tsx`, `EntityHistory.tsx` and `graphEntitySearch.ts` apply a reserved-key fallback. | Vitest label and real hash regression passed. PASS. | Browser runtime deferred. |
| BUG-03 | Curated Alert title was limited to event attributes. The Splunk normalizer and Statements adapter emit a bounded alias. Rust reads the safe legacy metadata projection. | All 4,850 expected synthetic Alert title aliases are checked per corpus result below, and offline exact/partial searches passed. PARTIAL. | Persisted title lookup still needs native qualification. |
| BUG-04 | Derived records exposed their ID as the only display name. `names.rs` projects the Case title/number and Triage verdict from evidence-backed facts. | 1,020 derived label facts rendered from synthetic B/E. PARTIAL. | Live labels and superseded revision visibility deferred. |
| BUG-05 | Focus mode filtered the loaded graph client-side. `Graph.tsx` always queries the KB. | Typecheck and mocked API search tests passed. PASS. | Browser interaction deferred. |
| BUG-06 | Load More raised the backend-capped limit. `api.ts` and `graphEntitySearch.ts` advance the existing offset. | Vitest passed 125 same-title results across seven requests with stable UUIDs and duplicate suppression. PASS. | Live query latency and concurrent-write pagination deferred. |
| BUG-07 | The generic IP relation mapped source and destination to one predicate. Splunk extraction now uses field roles. | A and B role and evidence ground truth passed. PASS. | Destination stays open pending ontology review. |
| BUG-08 | Regex mentions inherited the generic origin edge. Extraction uses mentioned and IOC roles. | A/B/E and the direct source-role regressions passed. PASS. | Historical bad edges remain visible for an approved audit. |
| BUG-09 | Provisional keys omitted source namespace. `canonical_keys.py` adds the curated opt-in namespace and record-scoped unresolved addresses. | Equivalent scope spellings, scoped shared-IP, cross-namespace, unscoped replay and false-merge assertions passed. PASS. | Historical candidates can coexist until reviewed. |
| BUG-10 | The enriched mapping overrode raw input. The normalizer separates source layers and records conflicts. | Conflicting timestamps and raw IP/Host test passed. PASS. | SOC must identify which freeze fields come from authoritative producer data. |
| BUG-11 | Degree counted fact rows. `graphEntitySearch.ts` counts distinct loaded Alert UUIDs with the graph's time and derived filters. | Hub C and frontend inverse/duplicate/blocked/expired-edge tests passed. PASS. | Loaded-view count has no denominator beyond the response. |
| BUG-12 | Graph fan-out depended on query row order and included edges outside the displayed valid time. `graph.rs` bounds distinct visible candidates and `Graph.tsx` surfaces the cap. | Rust checks and 250-Alert corpus passed. PARTIAL. | Native fan-out, index and latency tests remain. |
| BUG-13 | Search aliases applied a current-only predicate in a rewind. `names.rs`, `record_axis.rs` and `graph.rs` apply recorded-time visibility and ownership. | Literal query test passed. A PostgreSQL regression covers alias appearance, invalidation and paging and compiles under Clippy. PARTIAL. | Disposable PostgreSQL required for execution. |
| BUG-14 | SOC's freeze projection supplies source IP and selected metadata but omits authoritative destination IP, Host roles and routing scope. | Source review at `bc12f7c746e8981b78a347aad8f30fb67d9f3b92` completed. PARTIAL. | Producer change is outside this TKG branch. |
| BUG-15 | Entity-level deduplication erased field roles and citation paths. Python preserves source layer and field paths in evidence references. Both renderers retain the citations. | Synthetic provenance and Python-to-Rust curated candidate tests passed. PARTIAL. | Durable citation lookup and revision materialization deferred. |

## Task matrix

| Task | Status | Evidence |
| --- | --- | --- |
| TKG-GQ-01 | PASS | Source-to-graph findings and 15 defect dispositions above. |
| TKG-GQ-02 | PASS | SOC producer freeze, raw access and scope contract reviewed at the fixed SOC revision. |
| TKG-GQ-03 | PASS | Raw precedence, disagreement reporting and original field paths tested. |
| TKG-GQ-04 | PASS | Reviewed scalar, nested endpoint, account and IOC variants exercised in Python. |
| TKG-GQ-05 | PASS | A/B/C/D/E distinguish directional roles, generic addresses and prose mentions. |
| TKG-GQ-06 | PASS | Scoped and unresolved keys, case and alert authority, repeated title, and stable replays checked offline. |
| TKG-GQ-07 | PASS | Reviewed typed relations and open facts documented. The native validator accepts the generated candidate. |
| TKG-GQ-08 | PARTIAL | Read-side separation implemented. Its SQL needs live qualification. |
| TKG-GQ-09 | PARTIAL | Naming policy and fallbacks implemented. Persisted Case, Triage and legacy Alert naming needs runtime verification. |
| TKG-GQ-10 | PARTIAL | Exact/partial source-label fixtures, SQL escaping and frontend offset verified. Real SQL retrieval/ranking awaits PostgreSQL. |
| TKG-GQ-11 | PARTIAL | Shared time predicates, historical ownership and regression source in place. Live historical test awaits PostgreSQL. |
| TKG-GQ-12 | PARTIAL | Bounded visible traversal, separate distinct count and hub fixture. Native fan-out query requires a database. |
| TKG-GQ-13 | PASS | Read-only audit and two privacy/coverage regressions. Real export or repair was deferred. |
| TKG-GQ-14 | PASS | KB-wide paged query path is used in every graph focus state. |
| TKG-GQ-15 | PARTIAL | Canvas, results, related entities and history use readable labels. Persisted label and browser checks remain. |
| TKG-GQ-16 | PASS | Client tests verify offsets through seven pages and retain all distinct same-title rows. |
| TKG-GQ-17 | PARTIAL | Cap handling, valid-time queries and loaded Alert counts implemented. Hub navigation requires live browser and DB acceptance. |
| TKG-GQ-18 | PASS | Static contract comparison, Python contract suites and cross-language native candidate test passed. Live authorization acceptance remains a deployment gate. |
| TKG-GQ-19 | PASS | Five offline synthetic datasets qualified. Mock integration was tested separately. |
| TKG-GQ-20 | PASS | Recovery, scope, qualification, audit and handoff documented. |

## Qualification results

| Gate | Actual result |
| --- | --- |
| Python compileall | Exit 0. Bytecode cache outside the repository. |
| Python regressions | 226 tests passed, zero failures, exit 0. Two deployment config tests were explicitly excluded because they call Docker. |
| UserAccount | Targeted normalization-to-Statements and Python-to-Rust tests passed. |
| Mock reliability | 21 passed, zero failures, exit 0. The Docker and HTTP calls under test use mocks. |
| Rust formatting | `cargo fmt --all --check` exit 0. |
| Rust workspace check | `cargo check --workspace --locked` exit 0. Existing unused manifest-dependency warnings appeared. |
| Rust workspace Clippy | `cargo clippy --workspace --all-targets --locked -- -D warnings` exit 0. Existing unused manifest-dependency warnings appeared. |
| Rust store unit runner | 87 reported passed, zero failures and one ignored. 23 invocations returned early through the repository's DB guard. Targeted graph search/record-axis tests ran. |
| Rust server SOC unit runner | 11 passed, zero failures, zero ignored, 630 filtered, exit 0. The live receipt/materialization test was explicitly filtered. |
| Frontend | Typecheck, style guard and Vitest exit 0. Vitest passed 273 tests in 37 files. |
| Strict API and MCP contract comparison | Baseline route registrations, graph DTOs, schema files, native contract type, MCP handlers and migrations have no diff. |
| Privacy | Source and Statements tests omit credential-like values, URL query/fragment/userinfo, and untrusted prose. Audit output tests verify aggregation and bounded UUID sampling. |
| Native PostgreSQL / full application | Deferred. No approved disposable native database was available. |
| Graphify | Local AST index refreshed. SQL extraction reported its optional parser absent. |

The two Python test exclusions are `test_immutable_runner_remains_compatible` and `test_config_output_and_invalid_inputs`. This qualification did not run any Docker command, application or model service, real inference, operational graph extraction, or deployment.

## Synthetic graph metrics

Ground truth binds entity type, value and scope to relation subject, predicate, object, source field and valid time. Each case is normalized and rendered, then replayed with different delivery metadata. Search in this run evaluates exported label coverage. The web regression evaluates real client query parameters against a mocked response. Neither measures SQL performance or native graph writes.

| Dataset | Records | Entities / relations correct | Exact provenance | Directional roles | Alert names | Replay matches | Normalized records/s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| A | 20 | 50 / 40 | 40/40 | 40/40 | 20/20 | 20 | 1,172.6 |
| B | 100 | 230 / 130 | 130/130 | 40/40 | 80/80 | 100 | 1,294.3 |
| C | 250 | 500 / 250 | 250/250 | 250/250 | 250/250 | 250 | 2,241.2 |
| D | 500 | 1,500 / 1,000 | 1,000/1,000 | 500/500 | 500/500 | 500 | 2,304.8 |
| E | 5,000 | 11,500 / 6,500 | 6,500/6,500 | 2,000/2,000 | 4,000/4,000 | 5,000 | 2,328.0 |

Across the five datasets, there were zero normalization rejections, false merges, unexpected identity splits, unexpected duplicate entities or edges, and unsupported directional relations. Entity and relation precision and recall were 100% in each dataset. The 16 exact and 16 partial offline scope queries matched their ground truth. Dataset C linked one scoped IP to 250 distinct Alert identities. Dataset D exercised 12 tenant/source combinations and included ambiguous unscoped records. Dataset E's rates measure integrated normalization on synthetic inputs. The run's maximum RSS was 283,576 KiB. Cross-KB HTTP authorization, persisted graph consistency, and PostgreSQL performance were deferred. Reproduce the offline metrics with `python3 -m soorin.evaluation.graph_quality_datasets`.

## API compatibility and producer follow-up

Existing REST and MCP methods, paths, request/response field names, types, nullability, authentication and authorization checks, Statements envelope, and checksum v3 remain in place. The three curated profiles retain their existing selectors. The relevant changes are in values already supported by the contracts, including names, aliases, evidence references, relation confidence and replay status. Application routes use `{id}` and `{receipt}` for several path placeholders. The parameters in the brief, such as `{kb_id}` and `{receipt_id}`, refer to those same URL segments.

Agentic SOC `freeze()` provides Alert and evidence identifiers, rule metadata, occurrence and revision values, title, source binding, `src_ip`, and `llm_payload`. It does not consistently propagate authoritative destination IP, observed/source/destination Host, or routing scope. A future producer change can forward those bounded fields with explicit provenance from authorized OCSF or Splunk source records. Preserve the existing source clock and keep any fallback from the enriched payload attributable. The current SOC payload remains supported and the SOC checkout was left at `bc12f7c746e8981b78a347aad8f30fb67d9f3b92`.

## Existing graphs and offline audit

CAO and Demo graph data, entity UUIDs, identity registry and reviewed bindings, existing receipts, concrete document versions, persisted names, old relations, and database and application volumes were preserved. Current read-side projection can improve legacy labels when the KB already holds safe evidence. Historical incorrect edges or ambiguous identity groups remain candidates for investigation.

The audit accepts an already sanitized JSON object bounded to 16 MiB. It requires `schema_version="soorin.graph-audit-input.v1"` and the selected `kb_id` UUID. Collections `entities`, `facts`, `evidence` and `receipts` supply a `kb_id` on every row. The optional `complete` map declares explicit coverage for `entities`, `facts`, `evidence`, `identity` and `names`. Omitted coverage becomes an insufficient-evidence count where appropriate.

Entity rows can include `id`, `type`, `name`, `aliases`, `alert_title`, `canonical_key`, `network_scope`, `provisional` and `source_namespaces`. Fact rows use `id`, `subject_id`, `object_id`, `predicate`, `evidence_ids`, and optional version and interval fields. Evidence rows use `id` and `field_path`. A bound receipt row can include `expected_checksum` and `version_checksum` for the exact historical document version. The current document checksum is irrelevant to that comparison.

~~~sh
python3 -m soorin.evaluation.graph_snapshot_audit snapshot.json --kb-id "$SNAPSHOT_KB_ID"
~~~

The tool can produce JSON or human-readable text. With `--include-ids` it includes up to 20 authorized UUIDs per finding. It never echoes names, record values, proof digests, URI contents, or evidence IDs. It makes no network or data-store calls. A zero finding count with incomplete coverage is inconclusive.

A future authorized reconciliation starts with one named KB and a sanitized snapshot in dry-run mode. Compare current presentation and historical evidence, then classify read-side label fixes, evidence-backed alias additions, missing authorized source metadata, relation corrections, ambiguous identity candidates, and human decisions. Approve an idempotent change set for that KB, apply it transactionally, and use existing versioning and audit records for each change. Preserve source evidence, UUIDs, existing receipt bindings and exact document versions. Correct false relations by superseding them on the record axis. Validate the dry-run plan, before/after counts and representative history before any production change.

## Release status

Source, mock and offline acceptance support engineering review. Native graph and concurrent receipt qualification need an approved disposable PostgreSQL instance. End-to-end browser, production audit and Server55 deployment were deferred. The `checks.yml` push allowlist has no trigger for this feature branch. The handoff reports exact remote branch SHAs and observed CI status after synchronization.
