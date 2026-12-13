# Native model deployment and CPU acceptance

The Rust server reads authenticated **Workspace Settings** for Chat and
Embedding. Python `SOORIN_*` evaluation variables do not configure that server.
Reranking uses the administrator-only workspace runtime API. The optional model
profile does not affect basic application health or deterministic SOC alignment.

| Role | Pinned model revision | Container URL | QA loopback | Cache mount |
| --- | --- | --- | --- | --- |
| embedding | BAAI/bge-m3@5617a9f61b028005a4858fdac845db406aefb181 | http://models:8080/v1 | 127.0.0.1:2811 | /models/embedding |
| reranker | BAAI/bge-reranker-v2-m3@953dc6f6f85a1b2dbfca4c34a2796e7dde08d41e | http://models:8081 | 127.0.0.1:2812 | /models/reranker |
| NER | bnsapa/cybersecurity-ner@1ad52f1a7686a58da2a427c0706d8b868df47181 | http://models:8082/ner | 127.0.0.1:2813 | /models/ner |

One CPU image serves three independent containers: `models-embedding`, `models-reranker`, and opt-in `models-ner`. Each listens on its own private port 8080; `models-proxy` exposes the stable app-facing ports 8080/8081/8082. Each worker has its own read-only pinned cache, bounded queue and independent restart lifecycle. Source deployment publishes no model ports by default; diagnostics expose only embedding and reranking on loopback. NER's historical 2813 port applies to compatibility QA only.

## Prepare artifacts, then serve in a separate acceptance phase

Use [Artifact management](MODEL_ARTIFACT_MANAGEMENT.md) for bounded `download`
and offline `verify-artifacts` commands. `init` is a compatibility alias for
**download only**. It never loads a model. Production caches are read-only;
artifact preparation must explicitly mount the selected cache read-write.

Default isolated caps are 1.2 CPU / 3 GiB for embedding, 1.4 CPU / 3 GiB for reranker, and 0.25 CPU / 896 MiB for NER. Verify each enabled cache separately. Use the existing CPU image when its pinned revision is compatible. Follow [Source deployment](SOURCE_DEPLOYMENT.md) for profiles and readiness. No GPU or provider key is needed for local CPU execution.

Embedding and reranking inspect the first 512 tokens, with input bounded by
16,000 characters. Native reranking additionally bounds query/text to 4,000 /
8,000 characters. NER inspects the first 4,000 characters / 512 tokens, supports
English, and returns no English-model proposals for Persian/Arabic script.
BGE's multilingual input support is distinct from this English NER restriction.
Truncation and NER scores do not establish security confidence.

## Configure the native server

Obtain a workspace administrator session using the normal Utopia login/UI.
Supply UTOPIA_SESSION_TOKEN in the shell; never put credentials in Git or CLI
arguments. The helper fetches existing nonsecret settings before updating them.

```bash
python3 -m soorin.ops.models configure --base-url http://127.0.0.1:2526 \
  --qa-project soorin-tkg-v1-qa --approved-port 2526 \
  --workspace "$UTOPIA_WORKSPACE_ID" --embedding --reranker
# Also supply DEEPSEEK_API_KEY securely, then:
python3 -m soorin.ops.models configure --workspace "$UTOPIA_WORKSPACE_ID" --chat
```

Chat defaults to `https://api.deepseek.com`, model `deepseek-flash`, and
`chat_reasoning_effort=none`, translated to `thinking: {type: disabled}`.
Set DEEPSEEK_MODEL explicitly when the provider account requires another model.
Model aliases are provider-controlled, so a successful settings write is not a
connectivity test. Use Workspace Settings' authenticated connection test
(`POST /api/v1/workspaces/{id}/settings/test`) with synthetic input.

A remote Chat endpoint remains **blocked** until the gateway deployment
configuration in [Outbound privacy](OUTBOUND_PRIVACY.md) is complete. Do not add
an external provider to UTOPIA_MODEL_TRUSTED_ORIGINS to bypass that boundary.

Reranker settings are GET/PUT `/api/v1/workspaces/{id}/settings/reranker`.
The request is `{enabled,base_url,model,fallback}`; fallback defaults false.
Only trusted internal origins are supported for reranking. The Search UI reports
lexical-only retrieval and explicit reranker fallback.

## Embedding lineage and recovery

Document vectors carry a SHA256 fingerprint of endpoint, model revision/name
and configured dimension. Unknown legacy vectors and other fingerprints are
excluded from dense search. In-flight writes lock/check the current settings.
The per-turn query cache includes workspace UUID, fingerprint and exact text;
only finite, dimension-compatible successful vectors can enter it.

After changing model settings, POST
`/api/v1/workspaces/{id}/settings/embedding/backfill` as workspace admin.
The response queues at most 1,000 documents using the existing durable job
queue. Repeat until zero; inspect `soc_reembed_document` failures in Jobs.
Current live chunks are backfilled; superseded chunks remain lexical/graph
history and are not silently re-embedded or matched to incompatible vectors.

Read [Final acceptance](FINAL_ACCEPTANCE_REPORT.md) for actual model download,
inference, cache restart, memory and latency results. Fake-model contract tests
are not real-model acceptance.

## V1 baseline update

V1 baseline has no implicit NER activation in ingestion. `preview(..., ner=provider)` is an explicit review-only Python extension; CLI remains deterministic. Provider timeouts/errors preserve deterministic output. NER service proposal metadata uses the pinned public model@revision rather than a local cache path. These changes are MOCK TESTED; actual model inference is NOT RUN.

## Continuation wire contract and provider settings (2026-11-15)

The exact pinned `BAAI/bge-m3@5617a9f61b028005a4858fdac845db406aefb181`
identity selects the local CPU wire policy across document/ontology/name/query
consumers: <=16 texts, <=16,000 Unicode characters per window, and <=280,000
serialized request bytes (server ceiling 300,000). Input ordering, finite values
and dimension 1024 are checked. Long input windows form a normalized mean-vector
centroid; canonical source/evidence text remains intact. This is a retrieval
approximation, not proof of full semantic coverage: each model window still has
a 512-token model limit. Measure long-document relevance in the next model run.
Generic provider model IDs retain the original one-request/input and vector
magnitude behavior; they do not inherit BGE window pooling. Bare unpinned aliases
are not the qualified native CPU identity.

Each isolated worker has its own inference slot and configurable queue. Source defaults are embedding capacity 2 / timeout 6 seconds, reranker and NER capacity 1 / timeout 3 seconds. Historical unified queue limits do not apply. Each role listener also bounds request-handler threads to eight and read
waits to 15 seconds. Invalid requests are checked before queueing/loading;
422 means invalid request, 429 busy includes `Retry-After: 2`, and 503 indicates
inference failure. A failed partial client batch returns an error, not a shortened
success. Readiness now advertises batch/character/byte/queue limits. Real concurrent
embedding/ontology/reranker/NER pressure and cache restart are still runtime gates.

Chat bootstrap no longer invents a provider model or hardcodes the deployment
endpoint. Supply actual operator-approved values, with the credential in an
environment variable (never as an argument or in a report):

```bash
python3 -m soorin.ops.models configure --chat --workspace "$WORKSPACE_ID" \
  --base-url http://127.0.0.1:2526 --qa-project soorin-tkg-v1-qa --approved-port 2526 \
  --chat-base-url "$APPROVED_CHAT_BASE_URL" --chat-model "$APPROVED_CHAT_MODEL" \
  --chat-key-env ARVAN_API_KEY --chat-reasoning-effort none --chat-timeout-seconds 120
```

Missing endpoint/model values preserve existing settings or require explicit
configuration. Existing same-origin credentials are preserved; changing origin
with a stored key requires an explicit replacement credential. Credential-bearing
URLs, URL query tokens and fragments are rejected. Migration 10004 adds
`chat_timeout_seconds` (1..3600, existing-workspace default 300). The setting is an
idle read timeout for native direct streaming/nonstreaming connections; it does
not cap an otherwise progressing stream's total duration. Conversation clients
refresh when this setting changes. The Privacy Gateway retains its separate
30-second per-request stage limit and 120-second context TTL; protected responses
are buffered and decoded, not raw-provider streamed. No privacy boundary is
relaxed by selecting a longer workspace timeout. Real provider/gateway timeout,
tool continuation and citation behavior remain unverified here.

## V2 measured runtime and deployment policy

Keep the existing pinned embedding and reranker image and caches. NER is disabled for Server 55 V2; its QA activation is not a production requirement. Keep four embedding attempts and 30,000 ms wall budget. Provider failures retain their reservation; version-changed completion must not publish stale vectors. The historical 5K run recorded 3,226 stored and 1,774 reused current vectors, with 11 historical unfinished reservations subsequently addressed in source. Final-candidate runtime verification remains open. See [V2 report](STRUCTURAL_PIPELINE_EFFICIENCY_V2.md).
