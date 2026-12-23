//! Optional semantic lane for SOC statement documents. The statement body,
//! chronology, lexical index and authority proofs always use the full contract.
use crate::{llm_util, state::AppState};
use anyhow::{ensure, Context};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use utopia_core::models::{Document, LlmSettings};
use utopia_store::soorin_embeddings as vectors;
use uuid::Uuid;

pub fn curated(doc: &Document) -> bool {
    doc.source_id.is_some()
        && doc
            .external_key
            .as_deref()
            .is_some_and(|k| k.starts_with("statements:soorin-soc-v2:"))
}

fn bounded(value: &str, max: i32) -> anyhow::Result<i32> {
    let n = value.parse::<i32>()?;
    ensure!((1..=max).contains(&n), "SOC embedding policy out of bounds");
    Ok(n)
}

pub fn limits() -> anyhow::Result<(i32, i64)> {
    fn number(key: &str, default: &str, max: i32) -> anyhow::Result<i32> {
        match std::env::var(key) {
            Err(std::env::VarError::NotPresent) => bounded(default, max),
            value => bounded(&value?, max).with_context(|| format!("invalid {key}")),
        }
    }
    Ok((
        number("SOORIN_SOC_EMBED_ATTEMPTS", "4", 16)?,
        i64::from(number("SOORIN_SOC_EMBED_WALL_MS", "30000", 120000)?),
    ))
}

// Keep directed roles, titles, aliases and salient literals. Never infer a
// relationship from adjacency. Source and evidence IDs stay searchable in BM25.
fn projection(text: &str) -> anyhow::Result<String> {
    use std::collections::{BTreeMap, BTreeSet};
    let body: Value = serde_json::from_str(text)?;
    let mut names: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for row in body["n"].as_array().context("missing names")? {
        names
            .entry(row[0].as_str().context("invalid key")?)
            .or_default()
            .push(row[1].as_str().context("invalid name")?);
    }
    let mut labels = BTreeMap::new();
    let mut fields = BTreeSet::new();
    for row in body["e"].as_array().context("missing entities")? {
        let key = row[0].as_str().context("missing key")?;
        let kind = row[1].as_str().context("missing type")?;
        if kind == "EvidenceReference" {
            continue;
        }
        let mut values = names.remove(key).unwrap_or_default();
        if matches!(
            kind,
            "SecurityAlert" | "SecurityEvent" | "SplunkNotable" | "TriageDecision" | "SOCCase"
        ) && !values.is_empty()
        {
            values.remove(0);
        }
        let label = format!("{kind} {}", values.join(" / ")).trim().to_owned();
        fields.insert(label.clone());
        // The title occurs once, even when the alert has many directed edges.
        labels.insert(
            key,
            if kind == "SecurityAlert" {
                kind.to_owned()
            } else {
                label
            },
        );
    }
    let mut links = BTreeSet::new();
    for row in body["s"].as_array().context("missing statements")? {
        let verb = row[2].as_str().context("missing predicate")?;
        if matches!(
            verb,
            "supported by"
                | "has content checksum"
                | "has source record id"
                | "has structured attributes"
                | "has evidence metadata"
                | "has evidence manifest"
        ) {
            continue;
        }
        if let Some(subject) = row[1].as_str().and_then(|id| labels.get(id)) {
            if let Some(object) = row[3]
                .as_str()
                .and_then(|id| labels.get(id))
                .map(String::as_str)
                .or_else(|| row[4].as_str())
            {
                let link = format!("{subject} {verb} {object}");
                if link.len() <= 256 {
                    fields.remove(object);
                    links.insert(link);
                }
            }
        }
    }
    ensure!(!fields.is_empty(), "no semantic fields");
    let mut out = String::from("SOC ");
    for value in links.iter().chain(&fields) {
        if out.len() + value.len() + 3 > 512 {
            if value.starts_with("SecurityAlert ") {
                for ch in value.chars() {
                    if out.len() + ch.len_utf8() > 512 {
                        break;
                    }
                    out.push(ch);
                }
            }
            continue;
        }
        out.push_str(value);
        out.push_str(" | ");
    }
    ensure!(out.len() > 4, "no bounded semantic fields");
    Ok(out)
}

fn busy() -> anyhow::Error {
    anyhow::Error::new(utopia_core::Deferred::new(Duration::from_secs(3)))
        .context("soc_embedding_in_flight")
}

pub async fn run(
    state: &AppState,
    doc: &Document,
    settings: &LlmSettings,
    client: &utopia_llm::LlmClient,
) -> anyhow::Result<()> {
    run_with_limits(state, doc, settings, client, limits()?).await
}

pub(crate) async fn run_with_limits(
    state: &AppState,
    doc: &Document,
    settings: &LlmSettings,
    client: &utopia_llm::LlmClient,
    (cap, wall): (i32, i64),
) -> anyhow::Result<()> {
    let pool = &state.pool;
    let pending = vectors::pending(pool, doc.id, settings).await?;
    if pending.is_empty() {
        return Ok(());
    }
    let [(chunk, text)] = pending.as_slice() else {
        anyhow::bail!("unexpected SOC chunk count")
    };
    let input = projection(text)?;
    let model = vectors::identity(settings);
    let source = doc.source_id.context("missing SOC source")?;
    let scope: Option<(String, String, String)> = sqlx::query_as(
        "SELECT tenant_id,source_system,source_instance FROM soorin_effective_source_authorities WHERE source_id=$1",
    )
    .bind(source)
    .fetch_optional(pool)
    .await?;
    // Only the pinned CPU profile defines a stable encoding across occurrences.
    let reuse = scope.is_some()
        && settings.embed_model.as_deref() == Some(utopia_llm::SOORIN_CPU_EMBED_MODEL);
    let identity = json!([
        "soc-lean-v1/one-chunk/512B",
        settings.workspace_id,
        doc.kb_id,
        source,
        scope,
        model,
        input
    ]);
    let hash = Sha256::digest(identity.to_string().as_bytes());
    let digest: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    let lock = i64::from_be_bytes(hash[..8].try_into()?);
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(lock)
        .execute(&mut *tx)
        .await?;
    // Recheck after waiting for the content lock, including any document
    // revision that has not yet finished replacing its old chunks.
    let version:Option<i32>=sqlx::query_scalar(
        "SELECT c.doc_version FROM documents d JOIN chunks c ON c.document_id=d.id
         WHERE d.id=$1 AND d.sha256=$2 AND d.deleted_at IS NULL AND c.id=$3 AND c.superseded_at IS NULL
           AND c.doc_version=(SELECT max(version) FROM document_versions WHERE document_id=d.id)
           AND (c.embedding IS NULL OR c.embedding_model IS DISTINCT FROM $4 OR vector_norm(c.embedding)=0
                OR ($5::int IS NOT NULL AND vector_dims(c.embedding)<>$5)) FOR SHARE OF d")
        .bind(doc.id).bind(&doc.sha256).bind(chunk).bind(&model).bind(settings.embed_dim).fetch_optional(&mut *tx).await?;
    let Some(version) = version else {
        return Ok(());
    };
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM soorin_soc_embedding_work
        WHERE kb_id=$1 AND source_id=$2 AND digest=$3 AND expires_at>clock_timestamp())",
    )
    .bind(doc.kb_id)
    .bind(source)
    .bind(&digest)
    .fetch_one(&mut *tx)
    .await?;
    if active {
        return Err(busy());
    }
    let budget:Option<(i32,i64)>=sqlx::query_as(
        "INSERT INTO soorin_soc_embedding_work(document_id,version,chunk_id,kb_id,source_id,digest,outcome)
         VALUES($1,$2,$3,$4,$5,$6,'limited') ON CONFLICT(document_id,version) DO UPDATE
         SET chunk_id=$3,digest=$6,lease=NULL,expires_at=NULL,outcome='limited'
         WHERE soorin_soc_embedding_work.expires_at IS NULL OR soorin_soc_embedding_work.expires_at<=clock_timestamp()
         RETURNING attempts,charged_ms")
         .bind(doc.id).bind(version).bind(chunk).bind(doc.kb_id).bind(source).bind(&digest).fetch_optional(&mut *tx).await?;
    let (spent, charged) = budget.ok_or_else(busy)?;
    if reuse {
        let hit:Option<Vec<f32>>=sqlx::query_scalar(
            "SELECT c.embedding::real[] FROM soorin_soc_embedding_work w
             JOIN documents d ON d.id=w.document_id AND d.source_id=w.source_id AND d.kb_id=w.kb_id
             JOIN chunks c ON c.id=w.chunk_id AND c.document_id=d.id AND c.doc_version=w.version
             WHERE w.kb_id=$1 AND w.source_id=$2 AND w.digest=$3 AND w.outcome IN ('stored','reused')
               AND d.deleted_at IS NULL AND c.superseded_at IS NULL AND c.embedding_model=$4
               AND vector_norm(c.embedding)>0 AND vector_dims(c.embedding)=1024
               AND w.version=(SELECT max(version) FROM document_versions WHERE document_id=d.id) LIMIT 1")
            .bind(doc.kb_id).bind(source).bind(&digest).bind(&model).fetch_optional(&mut *tx).await?;
        if let Some(vector) = hit {
            let items = [(*chunk, vector)];
            vectors::write_tx(&mut tx, &items, settings).await?;
            sqlx::query("UPDATE soorin_soc_embedding_work SET outcome='reused' WHERE document_id=$1 AND version=$2").bind(doc.id).bind(version).execute(&mut *tx).await?;
            tx.commit().await?;
            vectors::request_index(pool, &items).await?;
            tracing::debug!("soc.embedding_reused");
            return Ok(());
        }
    }
    let reserved = (wall - charged).min(12000);
    if spent >= cap || reserved < 100 {
        tx.commit().await?;
        return Err(
            anyhow::Error::new(utopia_core::Terminal).context("soc_embedding_budget_limited")
        );
    }
    let lease = Uuid::now_v7();
    sqlx::query("UPDATE soorin_soc_embedding_work SET attempts=attempts+1,charged_ms=charged_ms+$3,lease=$4,
        expires_at=clock_timestamp()+interval '20 seconds',outcome='running' WHERE document_id=$1 AND version=$2")
        .bind(doc.id).bind(version).bind(reserved).bind(lease).execute(&mut *tx).await?;
    tx.commit().await?;
    let start = Instant::now();
    let result = tokio::time::timeout(Duration::from_millis(reserved as u64), async {
        let _permit = llm_util::acquire_embed(state, settings).await;
        let mut rows = client.embed(&[input]).await?;
        ensure!(rows.len() == 1, "unexpected embedding cardinality");
        Ok::<_, anyhow::Error>(rows.remove(0))
    })
    .await;
    // A disconnected request can still consume CPU. Never refund a timeout
    // or an abandoned lease. A stale completion cannot publish any vector.
    let elapsed = start.elapsed().as_millis() as i64;
    // Only a completed provider success proves the remaining reservation
    // unused. A transport error can leave remote inference running.
    let mut result = result.context("soc_embedding_timeout").and_then(|v| v);
    let mut tx = pool.begin().await?;
    if result.is_ok() {
        let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM documents d JOIN chunks c ON c.document_id=d.id
        WHERE d.id=$1 AND d.sha256=$2 AND d.deleted_at IS NULL AND c.id=$3 AND c.doc_version=$4
         AND c.superseded_at IS NULL AND c.doc_version=(SELECT max(version) FROM document_versions WHERE document_id=d.id) FOR SHARE OF d)")
        .bind(doc.id).bind(&doc.sha256).bind(chunk).bind(version).fetch_one(&mut *tx).await?;
        // A revision can land during inference. Finalize only our own
        // reservation and keep its full charge, even on a stale response.
        // Returning before commit would leave an orphaned running row.
        if !valid {
            result = Err(anyhow::anyhow!("soc_embedding_version_changed"));
        }
    }
    let refund = if result.is_ok() {
        (reserved - elapsed.max(1)).max(0)
    } else {
        0
    };
    let ok=sqlx::query("UPDATE soorin_soc_embedding_work SET charged_ms=charged_ms-$4,lease=NULL,expires_at=NULL,outcome=$5
        WHERE document_id=$1 AND version=$2 AND lease=$3 AND expires_at>clock_timestamp()")
        .bind(doc.id).bind(version).bind(lease).bind(refund).bind(if result.is_ok(){"stored"}else{"failed"}).execute(&mut *tx).await?;
    ensure!(ok.rows_affected() == 1, "soc_embedding_lease_lost");
    tracing::debug!(
        elapsed_ms = elapsed,
        attempt = spent + 1,
        success = result.is_ok(),
        "soc.embedding_attempt"
    );
    let vector = match result {
        Ok(v) => v,
        Err(e) => {
            tx.commit().await?;
            return Err(e);
        }
    };
    let items = [(*chunk, vector)];
    vectors::write_tx(&mut tx, &items, settings).await?;
    tx.commit().await?;
    vectors::request_index(pool, &items).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_and_role_sensitive() -> anyhow::Result<()> {
        for bad in ["-1", "0", "17", ""] {
            assert!(bounded(bad, 16).is_err());
        }
        let make = |id: &str, role: &str| {
            projection(
                &json!({"e":[["a","SecurityAlert"],["ip","IPAddress"],["ev","EvidenceReference"]],
        "n":[["a",id],["a","Alert title"],["ip","192.0.2.1"],["ev","private"]],
        "s":[[null,"a",role,"ip"],[null,"a","has content checksum",null,id]]})
                .to_string(),
            )
        };
        let a = make("unique", "source")?;
        assert_eq!(a, make("other", "source")?);
        assert_ne!(a, make("unique", "destination")?);
        assert!(
            a.contains("Alert title")
                && !a.contains("private")
                && !a.contains("unique")
                && a.len() <= 512
        );
        Ok(())
    }
}
