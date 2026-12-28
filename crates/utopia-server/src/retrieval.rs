//! 混合检索：BM25（Tantivy）+ 向量（pgvector）→ RRF 融合。
//! embedding 未配置或请求失败时静默降级为纯 BM25。
//!
//! Historical lexical recall uses PostgreSQL versioned chunks; current recall
//! uses Tantivy. Tokenization/ranking differ; both reload through KB/time filters.
//!
//! **两路并行，BM25 在阻塞线程池上跑**（#515）。`SearchIndex::search` 是同步的：
//! 切词、走 mmap 段、逐条取文档，跑多久就占一条 runtime 线程多久；仓库里另外六处
//! Tantivy 调用都包了 `spawn_blocking`，这里是每次提问都走的最热一处，从前没包，
//! 两核机器上两个人同时提问就把 SSE、健康检查一起卡住。两路从前还串着：BM25 跑完
//! 才去调嵌入端点，嵌入回来才查向量，而嵌入是一次网络往返、整个函数最贵的一项，
//! 跟 BM25 毫无依赖。并起来之后延迟是两路取大，不是相加。

use crate::llm_util;
use crate::state::AppState;
use utopia_core::models::ChunkView;
use utopia_core::AppResult;
use uuid::Uuid;

pub const QUERY_EMBED_SECONDS: u64 = 30;

// Only the HTTP search handler binds this per-request ceiling. Other callers
// retain deployment limits. Optional inference must leave room for hydration.
tokio::task_local! {
    pub static SEARCH_DEADLINE: tokio::time::Instant;
}

pub fn inference_window(seconds: u64, divisor: u32) -> std::time::Duration {
    let cap = std::time::Duration::from_secs(seconds);
    SEARCH_DEADLINE
        .try_with(|end| {
            let remaining = end.saturating_duration_since(tokio::time::Instant::now());
            cap.min(remaining / divisor)
        })
        .unwrap_or(cap)
}

const RECALL_PER_CHANNEL: usize = 24;

pub struct Retrieval {
    pub chunks: Vec<ChunkView>,
    pub metadata: serde_json::Value,
}

pub async fn hybrid(
    state: &AppState,
    kb_id: Uuid,
    workspace_id: Uuid,
    query: &str,
    top_k: usize,
    as_of: Option<chrono::DateTime<chrono::Utc>>,
    embeddings: Option<&mut llm_util::EmbedCache>,
) -> AppResult<Vec<ChunkView>> {
    Ok(
        hybrid_detailed(state, kb_id, workspace_id, query, top_k, as_of, embeddings)
            .await?
            .chunks,
    )
}

pub async fn hybrid_detailed(
    state: &AppState,
    kb_id: Uuid,
    workspace_id: Uuid,
    query: &str,
    top_k: usize,
    as_of: Option<chrono::DateTime<chrono::Utc>>,
    embeddings: Option<&mut llm_util::EmbedCache>,
) -> AppResult<Retrieval> {
    let mut exact = Vec::new();
    // A standalone IP is an exact observable-value query, not an authority
    // tuple. Skip semantic expansion only when exact evidence fills the page.
    if let Ok(ip) = query.trim().parse::<std::net::IpAddr>() {
        let ids = if top_k == 0 {
            Vec::new()
        } else {
            utopia_store::documents::soc_ip_value_chunks(
                &state.pool,
                kb_id,
                ip,
                as_of,
                top_k.min(100) as i64,
            )
            .await?
        };
        let chunks =
            utopia_store::documents::chunks_by_ids(&state.pool, kb_id, &ids, as_of).await?;
        let count = chunks.len();
        if count > 0 && count == top_k {
            return Ok(Retrieval {
                metadata: serde_json::json!({
                    "schema_version":"soorin.retrieval-metadata.v1","dense_executed":false,
                    "lexical_method":"exact_ip_value","lexical":"exact_ip_value",
                    "reranker_status":"skipped","candidate_count":ids.len(),
                    "retrieved_candidate_count":ids.len(),"unique_candidate_count":ids.len(),
                    "authorized_candidate_count":count,"rerank_candidate_count":0,
                    "rerank_batch_count":0,"fallback_reason":null,
                    "final_order":"document_time_desc","score_type":"exact_value","returned":count
                }),
                chunks,
            });
        }
        exact = chunks;
    }
    let lexical = async {
        let started = std::time::Instant::now();
        let result: AppResult<Vec<String>> = async {
            if let Some(when) = as_of {
                return utopia_store::documents::historical_lexical(
                    &state.pool,
                    kb_id,
                    query,
                    when,
                    RECALL_PER_CHANNEL as i64,
                )
                .await;
            }
            let search = state.search.clone();
            let kb = kb_id.to_string();
            let query = query.to_string();
            let hits =
                tokio::task::spawn_blocking(move || search.search(&kb, &query, RECALL_PER_CHANNEL))
                    .await
                    .map_err(|_| {
                        utopia_core::AppError::Other(anyhow::anyhow!("lexical_worker_unavailable"))
                    })?
                    .map_err(utopia_core::AppError::Other)?;
            Ok(hits.into_iter().map(|h| h.chunk_id).collect())
        }
        .await;
        if let Ok(ids) = &result {
            tracing::debug!(
                candidate_count = ids.len(),
                duration_ms = started.elapsed().as_millis(),
                "search.lexical_completed"
            );
        }
        result
    };
    let dense = async {
        let started = std::time::Instant::now();
        let result = vector_channel(state, kb_id, workspace_id, query, as_of, embeddings).await;
        if let Ok((ids, _)) = &result {
            tracing::debug!(
                executed = ids.is_some(),
                candidate_count = ids.as_ref().map_or(0, Vec::len),
                duration_ms = started.elapsed().as_millis(),
                "search.dense_completed"
            );
        }
        result
    };
    // `join!` 不是 `try_join!`：向量那一路失败是降级不是错误（见 vector_channel），
    // `try_join!` 会把模型故障变成检索报错
    let (lexical, vector) = tokio::join!(lexical, dense);
    let fusion_started = std::time::Instant::now();
    let lexical = lexical?;
    let (vector, dense_fallback) = vector?;
    let dense_executed = vector.is_some();
    let lists = channel_lists(lexical, vector);

    // Keep the bounded channel candidates until their record-time and document
    // filters have run: newer hits must not consume a historical query's limit.
    let candidate_limit = lists.iter().map(Vec::len).sum();
    let fused = utopia_search::rrf_fuse(&lists, candidate_limit);
    let ids: Vec<Uuid> = fused.iter().filter_map(|s| s.parse().ok()).collect();
    // Already authorized exact hits retain their prefix without another chunk fetch.
    let mut ids = ids;
    ids.retain(|id| !exact.iter().any(|e| e.id == *id));
    let hydration = std::time::Instant::now();
    let mut chunks =
        utopia_store::documents::chunks_by_ids(&state.pool, kb_id, &ids, as_of).await?;
    tracing::info!(
        duration_ms = hydration.elapsed().as_millis(),
        "search.hydration_completed"
    );
    // Only the graph-backed prefix is exact. Keep fallback hits out of
    // that classification and never let the reranker displace the prefix.
    let prefix = exact.len();
    let mut unique = ids;
    if prefix > 0 {
        unique.extend(exact.iter().map(|e| e.id));
        unique.sort_unstable();
        unique.dedup();
    }
    let authorized = chunks.len();
    tracing::debug!(
        candidate_count = candidate_limit,
        authorized_candidate_count = authorized,
        duration_ms = fusion_started.elapsed().as_millis(),
        "search.fusion_completed"
    );
    let rerank_started = std::time::Instant::now();
    let reranker = if top_k == 0 {
        crate::reranker::apply(&state.pool, workspace_id, query, &mut []).await?
    } else {
        crate::reranker::apply(&state.pool, workspace_id, query, &mut chunks).await?
    };
    tracing::info!(
        duration_ms = rerank_started.elapsed().as_millis(),
        historical = as_of.is_some(),
        candidates = authorized,
        "search.rerank_completed"
    );
    let order = if prefix > 0 {
        exact.append(&mut chunks);
        chunks = exact;
        if authorized == 0 {
            "document_time_desc".to_owned()
        } else {
            format!("exact_ip_then_{}", reranker.order(authorized))
        }
    } else {
        reranker.order(authorized).to_owned()
    };
    chunks.truncate(top_k);
    let lexical_method = if as_of.is_some() {
        "postgres_versioned_lexical"
    } else {
        "tantivy_bm25"
    };
    Ok(Retrieval {
        metadata: serde_json::json!({
            "schema_version":"soorin.retrieval-metadata.v1","dense_executed":dense_executed,"dense_fallback_reason":dense_fallback,
            "lexical_method":lexical_method,"lexical":lexical_method,"reranker_status":reranker.status,
            "candidate_count":candidate_limit+prefix,"retrieved_candidate_count":candidate_limit+prefix,
            "unique_candidate_count":unique.len(),"authorized_candidate_count":authorized+prefix,
            "rerank_candidate_count":reranker.candidates,"rerank_batch_count":reranker.batches,
            "fallback_reason":reranker.fallback_reason,"final_order":order,
            "score_type":if prefix > 0 && authorized == 0 {"exact_value"} else {"rank_fusion"},"returned":chunks.len()
        }),
        chunks,
    })
}

/// 向量那一路。没配嵌入模型、嵌入请求失败、回了空，都是 `Ok(None)`：检索照常，
/// 只剩 BM25——这就是模块头说的静默降级。向量查询本身失败仍是 `Err`：那是库的事，
/// 不是模型的事，吞掉会把坏库伪装成没配模型。
///
/// 这一轮已经嵌过这句话（挑口径、按名字查实体都会嵌问题）就直接用那个向量，不再读
/// 设置、不再调一次嵌入端点（#971 的后续）；新嵌成功的记进去给后面的用
async fn vector_channel(
    state: &AppState,
    kb_id: Uuid,
    workspace_id: Uuid,
    query: &str,
    as_of: Option<chrono::DateTime<chrono::Utc>>,
    cache: Option<&mut llm_util::EmbedCache>,
) -> AppResult<(Option<Vec<String>>, Option<&'static str>)> {
    let Some(settings) = utopia_store::settings::get(&state.pool, workspace_id).await? else {
        return Ok((None, None));
    };
    let model_id = utopia_store::soorin_embeddings::identity(&settings);
    let vector = match cache
        .as_deref()
        .and_then(|c| c.get(&settings, query))
        .cloned()
    {
        Some(v) => v,
        None => {
            let Some(client) = llm_util::embed_client(&settings) else {
                return Ok((None, None));
            };
            let started = std::time::Instant::now();
            let mut embeddings = match tokio::time::timeout(
                inference_window(QUERY_EMBED_SECONDS, 2),
                client.embed(&[query.to_string()]),
            )
            .await
            {
                Ok(Ok(v)) => v,
                failure => {
                    tracing::warn!(
                        duration_ms = started.elapsed().as_millis(),
                        timed_out = failure.is_err(),
                        "search.embedding_unavailable"
                    );
                    return Ok((
                        None,
                        Some(if failure.is_err() {
                            "embedding_timeout"
                        } else {
                            "embedding_failed"
                        }),
                    ));
                }
            };
            tracing::info!(
                duration_ms = started.elapsed().as_millis(),
                "search.embedding_completed"
            );
            if embeddings.is_empty() {
                return Ok((None, Some("invalid_embedding")));
            }
            let v = embeddings.remove(0);
            if !llm_util::EmbedCache::valid(&settings, &v) {
                return Ok((None, Some("invalid_embedding")));
            }
            if let Some(cache) = cache {
                cache.insert(&settings, query, v.clone());
            }
            v
        }
    };
    let started = std::time::Instant::now();
    let ids = utopia_store::documents::vector_search_model(
        &state.pool,
        kb_id,
        &vector,
        RECALL_PER_CHANNEL as i64,
        as_of,
        Some(&model_id),
    )
    .await?;
    tracing::info!(
        duration_ms = started.elapsed().as_millis(),
        "search.vector_completed"
    );
    Ok((
        Some(ids.into_iter().map(|id| id.to_string()).collect()),
        None,
    ))
}

/// 送进 RRF 的列表：BM25 恒在第一位，向量有就在第二位。顺序钉死、不看谁先回来——
/// 今天的 RRF 不看顺序，将来若给通道加权就看了，不能让它取决于哪路网络快。
fn channel_lists(bm25: Vec<String>, vector: Option<Vec<String>>) -> Vec<Vec<String>> {
    let mut lists = vec![bm25];
    if let Some(vector) = vector {
        lists.push(vector);
    }
    lists
}

#[cfg(test)]
mod tests {
    use super::channel_lists;

    #[test]
    fn the_channels_keep_their_places_whichever_answered_first() {
        let lists = channel_lists(vec!["b".into()], Some(vec!["v".into()]));
        assert_eq!(lists, vec![vec!["b".to_string()], vec!["v".to_string()]]);
    }

    #[test]
    fn a_missing_vector_channel_leaves_bm25_alone() {
        let lists = channel_lists(vec!["b".into()], None);
        assert_eq!(lists, vec![vec!["b".to_string()]]);
    }
}

#[cfg(test)]
#[path = "retrieval_tests.rs"]
mod retrieval_tests;
