//! Recoverable SOC ingestion saga using the existing durable Utopia job queue.
//! Registration precedes Statements submission. Binding waits for materialization.
use crate::{auth::AuthUser, error::ApiResult, state::AppState};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use utopia_core::{models::Role, AppError};
use uuid::Uuid;

pub async fn bind_tenant(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(kb): Path<Uuid>,
    Json(value): Json<Value>,
) -> ApiResult<Json<Value>> {
    utopia_store::access::require_kb(&state.pool, &user, kb, Role::Admin).await?;
    let tenant = field(&value, "tenant_id")?;
    let system = field(&value, "source_system")?;
    let instance = field(&value, "source_instance")?;
    let result=sqlx::query("INSERT INTO soorin_kb_tenants(kb_id,tenant_id,source_system,source_instance) VALUES($1,$2,$3,$4) ON CONFLICT(kb_id) DO UPDATE SET tenant_id=EXCLUDED.tenant_id WHERE soorin_kb_tenants.tenant_id=EXCLUDED.tenant_id AND soorin_kb_tenants.source_system=EXCLUDED.source_system AND soorin_kb_tenants.source_instance=EXCLUDED.source_instance")
        .bind(kb).bind(tenant).bind(system).bind(instance).execute(&state.pool).await?;
    if result.rows_affected() == 0 {
        return Err(AppError::Conflict("KB tenant/source binding is immutable".into()).into());
    }
    utopia_store::audit::record(
        &state.pool,
        Some(kb),
        user.id,
        "soc.tenant_bound",
        "knowledge_base",
        Some(kb),
        json!({"configured":true}),
    )
    .await?;
    Ok(Json(json!({"ok":true})))
}

pub(super) fn source_key(event: &Value) -> anyhow::Result<String> {
    Ok(serde_json::to_string(&json!([
        event["tenant_id"],
        event["source_system"],
        event["source_instance"],
        event["source_record_id"],
        event["event_type"]
    ]))?)
}

pub(super) fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn field<'a>(value: &'a Value, key: &str) -> anyhow::Result<&'a str> {
    value[key]
        .as_str()
        .filter(|v| !v.trim().is_empty() && v.chars().count() <= 512)
        .ok_or_else(|| anyhow::anyhow!("invalid SOC field {key}"))
}

pub fn validate(event: &Value) -> anyhow::Result<()> {
    super::soc_event_validation::validate(event)?;
    anyhow::ensure!(
        event["schema_version"] == "soorin.soc.knowledge-event.v1",
        "unsupported_soc_schema"
    );
    anyhow::ensure!(
        event["content_checksum_version"] == "soorin.source-content.sha256.v3",
        "SOC runtime requires checksum v3; historical Statements routes remain available"
    );
    for key in [
        "tenant_id",
        "source_system",
        "source_instance",
        "source_record_id",
        "event_type",
        "event_id",
    ] {
        field(event, key)?;
    }
    for key in ["event_time", "observed_at", "recorded_at"] {
        chrono::DateTime::parse_from_rfc3339(field(event, key)?)?;
    }
    let entities = event["entities"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("entities_required"))?;
    anyhow::ensure!(
        !entities.is_empty() && entities.len() <= 128,
        "invalid_entity_count"
    );
    let mut ids = std::collections::HashSet::new();
    for entity in entities {
        let id = field(entity, "entity_id")?;
        anyhow::ensure!(
            id.starts_with("soorin:") && ids.insert(id),
            "invalid_or_duplicate_canonical_id"
        );
        field(entity, "entity_type")?;
        field(entity, "normalized_value")?;
    }
    for relation in event["relations"].as_array().into_iter().flatten() {
        anyhow::ensure!(
            relation["confidence_category"] != "model_proposed",
            "model proposals require review before ingestion"
        );
        anyhow::ensure!(
            ids.contains(field(relation, "subject_entity_id")?)
                && ids.contains(field(relation, "object_entity_id")?),
            "dangling_relation"
        );
    }
    anyhow::ensure!(
        event["content_checksum"].as_str() == Some(source_checksum(event)?.as_str()),
        "source_checksum_mismatch"
    );
    Ok(())
}

pub(super) fn source_checksum(event: &Value) -> anyhow::Result<String> {
    let mut source = event.clone();
    let source = source
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("event_must_be_object"))?;
    for key in [
        "content_checksum",
        "content_checksum_version",
        "recorded_at",
        "processed_at",
        "delivery_id",
    ] {
        source.remove(key);
    }
    if let Some(facts) = source.get_mut("facts").and_then(Value::as_array_mut) {
        for fact in facts {
            if let Some(row) = fact.as_object_mut() {
                row.remove("recorded_at");
            }
        }
    }
    canonicalize_source(source)?;
    let bytes = format!(
        "soorin.source-content.sha256.v3\0{}",
        python_json(&Value::Object(source.clone()))?
    );
    Ok(hex_digest(bytes.as_bytes()))
}

fn canonicalize_source(source: &mut serde_json::Map<String, Value>) -> anyhow::Result<()> {
    fn time(row: &mut serde_json::Map<String, Value>, key: &str) -> anyhow::Result<()> {
        if let Some(value) = row.get_mut(key) {
            if value.is_null() {
                row.remove(key);
            } else {
                let parsed = chrono::DateTime::parse_from_rfc3339(
                    value
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("soc_time_invalid"))?,
                )?;
                *value = json!(parsed
                    .to_utc()
                    .to_rfc3339_opts(chrono::SecondsFormat::Micros, true));
            }
        }
        Ok(())
    }
    fn set(row: &mut serde_json::Map<String, Value>, key: &str) {
        let list = row
            .entry(key)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap();
        list.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
        list.dedup();
    }
    for key in ["event_time", "observed_at"] {
        time(source, key)?;
    }
    source.retain(|_, v| !v.is_null());
    for key in ["attributes", "vendor_fields"] {
        source.entry(key).or_insert_with(|| json!({}));
    }
    set(source, "source_references");
    for (collection, id, set_key) in [
        ("entities", "entity_id", "aliases"),
        ("relations", "relation_id", "evidence_ids"),
        ("facts", "fact_id", "evidence_ids"),
        ("evidence", "evidence_id", "source_event_ids"),
    ] {
        let rows = source
            .entry(collection)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap();
        for row in rows.iter_mut() {
            let row = row.as_object_mut().unwrap();
            row.retain(|_, v| !v.is_null());
            for key in ["valid_from", "valid_to", "observed_at", "invalidated_at"] {
                time(row, key)?;
            }
            set(row, set_key);
        }
        rows.sort_by(|a, b| a[id].as_str().cmp(&b[id].as_str()));
    }
    Ok(())
}

// v3 uses Python's shortest float spelling, including signed/zero-padded
// exponents. serde_json's numeric exponent spelling differs (1e-7 vs 1e-07).
fn python_json(value: &Value) -> anyhow::Result<String> {
    Ok(match value {
        Value::Array(rows) => format!(
            "[{}]",
            rows.iter()
                .map(python_json)
                .collect::<anyhow::Result<Vec<_>>>()?
                .join(",")
        ),
        Value::Object(row) => format!(
            "{{{}}}",
            row.iter()
                .map(|(key, value)| Ok(format!(
                    "{}:{}",
                    serde_json::to_string(key)?,
                    python_json(value)?
                )))
                .collect::<anyhow::Result<Vec<_>>>()?
                .join(",")
        ),
        Value::Number(number) if number.is_f64() => {
            let raw = number.to_string();
            if let Some((mantissa, exponent)) = raw.split_once('e') {
                let exp: i32 = exponent.parse()?;
                let mantissa = mantissa.strip_suffix(".0").unwrap_or(mantissa);
                if (-4..16).contains(&exp) {
                    let text = number.as_f64().unwrap().to_string();
                    if text.contains('.') {
                        text
                    } else {
                        format!("{text}.0")
                    }
                } else {
                    format!("{mantissa}e{exp:+03}")
                }
            } else if number.as_f64().unwrap().abs() >= 1e16 {
                let negative = raw.starts_with('-');
                let digits = raw.trim_start_matches('-').trim_end_matches(".0");
                let exponent = digits.len() - 1;
                let significant = digits.trim_end_matches('0');
                let mantissa = if significant.len() > 1 {
                    format!("{}.{}", &significant[..1], &significant[1..])
                } else {
                    significant.to_owned()
                };
                format!(
                    "{}{mantissa}e+{exponent:02}",
                    if negative { "-" } else { "" }
                )
            } else {
                raw
            }
        }
        _ => serde_json::to_string(value)?,
    })
}

pub async fn ingest(
    State(state): State<AppState>,
    Path(source_id): Path<Uuid>,
    headers: HeaderMap,
    Json(event): Json<Value>,
) -> ApiResult<Json<Value>> {
    admit(state, source_id, headers, event, false).await
}

/// This proof may only be used for events produced by the authenticated
/// curated adapter. A native canonical-event client supplies its own evidence.
pub(super) async fn admit_curated(
    state: AppState,
    source_id: Uuid,
    headers: HeaderMap,
    event: Value,
) -> ApiResult<Json<Value>> {
    admit(state, source_id, headers, event, true).await
}

fn curated_source_proof(event: &Value) -> Option<Value> {
    if event["source_system"] != "splunk"
        || !matches!(
            event["curated_payload_version"].as_str(),
            None | Some("agentic-soc.splunk.llm-payload.v1")
        )
    {
        return None;
    }
    let record = event["source_record_id"].as_str()?;
    let evidence_id = format!("splunk:{record}");
    let mut matching = event["evidence"].as_array()?.iter().filter(|item| {
        item["evidence_id"] == evidence_id
            && item["source_record_id"] == record
            && item["source_system"] == event["source_system"]
            && item["source_instance"] == event["source_instance"]
            && item["source_revision_id"] == event["source_revision_id"]
            && matches!(
                item["field_path"].as_str(),
                Some("raw_record" | "llm_payload")
            )
    });
    let candidate = matching.next()?;
    let checksum = candidate["checksum"].as_str()?;
    if matching.next().is_some()
        || checksum.len() != 64
        || !checksum
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let mut proof = json!({
        "evidence_id": evidence_id,
        "source_record_id": record,
        "source_system": event["source_system"],
        "source_instance": event["source_instance"],
        "field_path": candidate["field_path"],
        "checksum": checksum
    });
    if let Some(revision) = event["source_revision_id"].as_str() {
        proof["source_revision_id"] = json!(revision);
    }
    Some(json!([proof]))
}

async fn admit(
    state: AppState,
    source_id: Uuid,
    headers: HeaderMap,
    event: Value,
    trusted_curated: bool,
) -> ApiResult<Json<Value>> {
    let source = utopia_store::sources::get(&state.pool, source_id).await?;
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    if source.kind != "statements"
        || !token.is_some_and(|v| {
            super::sources_routes::push_key_matches(source.ingest_token.as_deref(), v)
        })
    {
        return Err(AppError::Unauthorized.into());
    }
    if !trusted_curated {
        let managed_connector: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM soorin_source_authorities WHERE source_id=$1 AND connector_id IS NOT NULL)")
            .bind(source_id).fetch_one(&state.pool).await?;
        if managed_connector {
            return Err(AppError::Forbidden.into());
        }
    }
    let started = std::time::Instant::now();
    tracing::debug!(%source_id, kb_id=%source.kb_id, "soc.received");
    super::soc_event_validation::storage_policy(
        &event,
        std::env::var("UTOPIA_SOC_ALLOW_SENSITIVE_PAYLOAD").as_deref() == Ok("1"),
    )
    .map_err(|_| AppError::Validation("soc_sensitive_payload_policy".into()))?;
    validate(&event).map_err(|_| AppError::Validation("invalid SOC knowledge event".into()))?;
    let legacy_source:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM documents WHERE source_id=$1) AND NOT EXISTS(SELECT 1 FROM soorin_ingestion_receipts WHERE source_id=$1)").bind(source_id).fetch_one(&state.pool).await?;
    if legacy_source {
        return Err(AppError::Conflict("native SOC receipts require a dedicated empty Statements source; preserve existing source documents".into()).into());
    }
    let binding: Option<(String, String, String)> = sqlx::query_as(
        "SELECT tenant_id,source_system,source_instance FROM soorin_effective_source_authorities e WHERE source_id=$1 AND NOT EXISTS(SELECT 1 FROM soorin_workspace_kbs w WHERE w.kb_id=e.kb_id AND NOT w.active) AND NOT EXISTS(SELECT 1 FROM soorin_source_authorities a WHERE a.source_id=e.source_id AND NOT a.active)",
    )
    .bind(source_id)
    .fetch_optional(&state.pool)
    .await?;
    if !binding.is_some_and(|(tenant, system, instance)| {
        event["tenant_id"] == tenant
            && event["source_system"] == system
            && event["source_instance"] == instance
    }) {
        return Err(AppError::NotFound.into());
    }
    let key = source_key(&event)?;
    let run = headers
        .get("x-soorin-acceptance-run")
        .map(|h| {
            h.to_str()
                .ok()
                .and_then(|v| Uuid::parse_str(v).ok())
                .ok_or_else(|| AppError::Validation("invalid acceptance run".into()))
        })
        .transpose()?;
    let mut tx = state.pool.begin().await?;
    // A retirement that wins this lock must also win against in-flight normalization.
    let enabled: Option<bool> = sqlx::query_scalar("SELECT w.active AND a.active FROM soorin_workspace_kbs w JOIN soorin_source_authorities a USING(kb_id) WHERE w.kb_id=$1 AND a.source_id=$2 FOR SHARE OF w,a")
        .bind(source.kb_id).bind(source_id).fetch_optional(&mut *tx).await?;
    if enabled == Some(false) {
        return Err(AppError::NotFound.into());
    }
    // Serialize admission of revisions for this source record, including ordinary writers.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1),hashtext($2))")
        .bind(source_id.to_string())
        .bind(&key)
        .execute(&mut *tx)
        .await?;
    let occupied: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM soorin_ingestion_receipts
         WHERE source_id = $1 AND source_key = $2 AND acceptance_run IS DISTINCT FROM $3)",
    )
    .bind(source_id)
    .bind(&key)
    .bind(run)
    .fetch_one(&mut *tx)
    .await?;
    if occupied {
        return Err(AppError::Conflict("synthetic_record_range_occupied".into()).into());
    }
    let proposed = Uuid::now_v7();
    let checksum = field(&event, "content_checksum")?;
    let prior = if let Some(proof) = trusted_curated
        .then(|| curated_source_proof(&event))
        .flatten()
    {
        let matches: Vec<(Uuid, String, bool)> = sqlx::query_as(
            "SELECT id, status, checksum = $5 AS exact
             FROM soorin_ingestion_receipts
             WHERE source_id = $1 AND source_key = $2 AND acceptance_run IS NOT DISTINCT FROM $3
               AND (payload->'evidence') @> $4::jsonb
               AND (payload->>'source_revision_id') IS NOT DISTINCT FROM $6
               AND (payload->>'curated_payload_version') IS NOT DISTINCT FROM $7
               AND kb_id = $8
             ORDER BY exact DESC, id LIMIT 2",
        )
        .bind(source_id)
        .bind(&key)
        .bind(run)
        .bind(proof)
        .bind(checksum)
        .bind(event["source_revision_id"].as_str())
        .bind(event["curated_payload_version"].as_str())
        .bind(source.kb_id)
        .fetch_all(&mut *tx)
        .await?;
        match matches.as_slice() {
            [] => None,
            [(id, status, _)] | [(id, status, true), ..] => Some((*id, status.clone())),
            _ => return Err(AppError::Conflict("ambiguous_curated_source_replay".into()).into()),
        }
    } else {
        None
    };
    let (receipt, status): (Uuid, String) = if let Some(receipt) = prior {
        receipt
    } else {
        let inserted = sqlx::query_as(
            "INSERT INTO soorin_ingestion_receipts(id,kb_id,source_id,source_key,checksum,payload,acceptance_run)
             VALUES($1,$2,$3,$4,$5,$6,$7)
             ON CONFLICT(source_id,source_key,checksum) DO NOTHING RETURNING id,status",
        )
        .bind(proposed).bind(source.kb_id).bind(source_id).bind(&key).bind(checksum).bind(&event).bind(run)
        .fetch_optional(&mut *tx).await?;
        match inserted {
            Some(row) => row,
            None => {
                sqlx::query_as(
                    "SELECT id,status FROM soorin_ingestion_receipts
                 WHERE kb_id=$1 AND source_id=$2 AND source_key=$3 AND checksum=$4
                   AND acceptance_run IS NOT DISTINCT FROM $5",
                )
                .bind(source.kb_id)
                .bind(source_id)
                .bind(&key)
                .bind(checksum)
                .bind(run)
                .fetch_one(&mut *tx)
                .await?
            }
        }
    };
    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT j.id FROM jobs j JOIN soorin_ingestion_receipts r ON r.job_id=j.id WHERE r.id=$1",
    )
    .bind(receipt)
    .fetch_optional(&mut *tx)
    .await?;
    let job = if !matches!(status.as_str(), "bound" | "quarantined") && existing.is_none() {
        let id = utopia_store::jobs::enqueue_with_max_attempts_tx(
            &mut tx,
            "soc_ingest",
            json!({"receipt_id":receipt,"kb_id":source.kb_id,"source_id":source_id}),
            5,
        )
        .await?;
        sqlx::query("UPDATE soorin_ingestion_receipts SET job_id=$2 WHERE id=$1")
            .bind(receipt)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        Some(id)
    } else {
        existing
    };
    tx.commit().await?;
    tracing::debug!(%source_id, kb_id=%source.kb_id, receipt_id=%receipt, job_id=?job,
        replayed=receipt!=proposed, duration_ms=started.elapsed().as_millis(), "soc.receipt_created");
    Ok(Json(
        json!({"schema_version":"soorin.ingestion-receipt.v1","receipt_id":receipt,"job_id":job,"status":status,"replayed":receipt!=proposed}),
    ))
}

// V2 changes only generated field evidence. Explicit canonical evidence
// identities and derived artifacts keep their independent graph semantics.
fn attachments(event: &Value) -> bool {
    curated_source_proof(event).is_some()
        && !event["entities"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|e| e["entity_type"] == "EvidenceReference")
}

fn render(event: &Value) -> anyhow::Result<Value> {
    render_profile(event, attachments(event))
}

fn render_profile(event: &Value, manifest_only: bool) -> anyhow::Result<Value> {
    let mut entities = Vec::new();
    let mut names = Vec::new();
    let mut statements = Vec::new();
    let when = event["event_time"].clone();
    let qualifiers = json!({"tenant_id":event["tenant_id"],"source_system":event["source_system"],"source_instance":event["source_instance"],"source_record_id":event["source_record_id"],"confidence_category":"observed"});
    for entity in event["entities"].as_array().unwrap() {
        entities.push(json!([entity["entity_id"], entity["entity_type"], true]));
        names.push(json!([
            entity["entity_id"],
            entity["normalized_value"],
            null
        ]));
        for alias in entity["aliases"].as_array().into_iter().flatten() {
            if alias != &entity["normalized_value"] {
                names.push(json!([entity["entity_id"], alias, null]));
            }
        }
    }
    for relation in event["relations"].as_array().into_iter().flatten() {
        let mut q = qualifiers.clone();
        q["evidence_ids"] = json!(serde_json::to_string(&relation["evidence_ids"])?);
        q["confidence_category"] = relation["confidence_category"].clone();
        statements.push(json!([
            null,
            relation["subject_entity_id"],
            field(relation, "relation_type")?
                .to_lowercase()
                .replace('_', " "),
            relation["object_entity_id"],
            null,
            q,
            relation.get("valid_from").unwrap_or(&when),
            relation.get("valid_to").unwrap_or(&Value::Null)
        ]));
    }
    for fact in event["facts"].as_array().into_iter().flatten() {
        anyhow::ensure!(
            fact["confidence_category"] != "model_proposed",
            "model proposals require review"
        );
        let object = fact.get("object_entity_id").unwrap_or(&Value::Null);
        let literal = if object.is_null() {
            json!(fact["object_value"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| fact["object_value"].to_string()))
        } else {
            Value::Null
        };
        let mut q = qualifiers.clone();
        q["evidence_ids"] = json!(serde_json::to_string(&fact["evidence_ids"])?);
        q["confidence_category"] = fact["confidence_category"].clone();
        statements.push(json!([
            null,
            fact["subject_entity_id"],
            field(fact, "predicate")?.to_lowercase().replace('_', " "),
            object,
            literal,
            q,
            fact.get("valid_from").unwrap_or(&when),
            fact.get("valid_to").unwrap_or(&Value::Null)
        ]));
    }
    let derived_anchor = match event["curated_payload_version"].as_str() {
        Some("agentic-soc.triage-result.v1") => Some("TriageDecision"),
        Some("agentic-soc.case-record.v1") => Some("SOCCase"),
        _ => None,
    };
    let decision_id = &event["source_record_id"];
    let anchor = &event["entities"]
        .as_array()
        .unwrap()
        .iter()
        .min_by_key(|entity| match entity["entity_type"].as_str() {
            Some("TriageDecision")
                if derived_anchor == Some("TriageDecision")
                    && &entity["source_identifiers"]["soc_decision_id"] == decision_id =>
            {
                0
            }
            Some("SOCCase") if derived_anchor == Some("SOCCase") => 0,
            Some("SecurityAlert") => 1,
            Some("SplunkNotable") => 2,
            Some("SecurityEvent") => 3,
            _ => 10,
        })
        .unwrap()["entity_id"];
    for evidence in event["evidence"]
        .as_array()
        .filter(|_| !manifest_only)
        .into_iter()
        .flatten()
    {
        let seed = format!(
            "{}|{}|{}|{}",
            field(event, "tenant_id")?,
            field(event, "source_system")?,
            field(event, "source_instance")?,
            field(evidence, "evidence_id")?
        );
        let evidence_id = format!("soorin:evidence:{}", hex_digest(seed.as_bytes()));
        entities.push(json!([evidence_id, "EvidenceReference", true]));
        names.push(json!([evidence_id, evidence["evidence_id"], null]));
        statements.push(json!([
            null,
            anchor,
            "supported by",
            evidence_id,
            null,
            qualifiers,
            when,
            null
        ]));
        statements.push(json!([
            null,
            evidence_id,
            "has evidence metadata",
            null,
            serde_json::to_string(evidence)?,
            qualifiers,
            when,
            null
        ]));
    }
    for (predicate, value) in [
        ("has content checksum", event["content_checksum"].clone()),
        ("has source record id", event["source_record_id"].clone()),
        (
            "has structured attributes",
            json!(serde_json::to_string(&event["attributes"])?),
        ),
        (
            "has evidence manifest",
            json!(serde_json::to_string(&event["evidence"])?),
        ),
    ] {
        statements.push(json!([
            null, anchor, predicate, null, value, qualifiers, when, null
        ]));
    }
    let key = serde_json::to_string(&json!([
        event["tenant_id"],
        event["source_system"],
        event["source_instance"],
        event["source_record_id"],
        event["event_type"]
    ]))?;
    let digest = hex_digest(key.as_bytes());
    Ok(
        json!({"external_id":format!("soorin-soc-v2:{}:{}",field(event,"tenant_id")?,&digest[..24]),"doc_time":when,"e":entities,"s":statements,"n":names}),
    )
}

/// A hint only. The existing timer covers races, lock contention and overflow.
/// Prefer older waiters. Never change retry counters or release a failed job.
pub(crate) async fn wake_projected(pool: &sqlx::PgPool, kb: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "SELECT soorin_wake_receipt(w.id,w.job_id) FROM (
            SELECT r.id,r.job_id FROM soorin_ingestion_receipts r
            JOIN jobs j ON j.id=r.job_id
            WHERE r.kb_id=$1 AND r.status='submitted' AND r.failure_code='soc_materialization_pending'
              AND j.kind='soc_ingest' AND (j.status='running' OR
                (j.status='queued' AND j.failure_class='deferred' AND j.run_at>now()))
            ORDER BY r.updated_at,r.id LIMIT 32 FOR UPDATE OF j SKIP LOCKED
        ) w")
        .bind(kb).execute(pool).await?;
    Ok(())
}

pub async fn process(state: &AppState, id: Uuid) -> anyhow::Result<()> {
    let (kb, source_id, event, status): (Uuid, Uuid, Value, String) = sqlx::query_as(
        "SELECT kb_id,source_id,payload,status FROM soorin_ingestion_receipts WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&state.pool)
    .await?;
    if matches!(status.as_str(), "bound" | "quarantined") {
        return Ok(());
    }
    // Durable short lease: no pool connection is pinned while waiting for a
    // source, and cancellation/crash releases ownership by expiration.
    let owner = Uuid::now_v7();
    let acquired=sqlx::query("INSERT INTO soorin_ingestion_leases(source_id,owner,expires_at) VALUES($1,$2,now()+interval '2 minutes') ON CONFLICT(source_id) DO UPDATE SET owner=$2,expires_at=now()+interval '2 minutes' WHERE soorin_ingestion_leases.expires_at<now()")
        .bind(source_id).bind(owner).execute(&state.pool).await?;
    if acquired.rows_affected() != 1 {
        sqlx::query("UPDATE soorin_ingestion_receipts SET failure_code='soc_source_busy_retry',updated_at=now() WHERE id=$1 AND status NOT IN ('bound','quarantined') AND failure_code IS NULL")
            .bind(id).execute(&state.pool).await?;
        return Err(wait_for_dependency("soc_source_busy_retry"));
    }
    let status: String =
        sqlx::query_scalar("SELECT status FROM soorin_ingestion_receipts WHERE id=$1")
            .bind(id)
            .fetch_one(&state.pool)
            .await?;
    let started = std::time::Instant::now();
    tracing::debug!(receipt_id=%id, kb_id=%kb, %source_id, "soc.materialization_started");
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(90),
        process_locked(state, id, kb, source_id, &event, &status),
    )
    .await;
    let result = result.unwrap_or_else(|_| Err(anyhow::anyhow!("soc_ingest_timeout_retry")));
    if let Err(error) = &result {
        let message = error.to_string();
        let code = [
            "soc_materialization_pending",
            "soc_revision_predecessor_pending",
            "soc_revision_predecessor_failed",
            "soc_document_failed",
            "soc_document_repair_required",
            "soc_binding_rejected",
            "soc_identity_conflict",
        ]
        .into_iter()
        .find(|code| message.starts_with(code))
        .unwrap_or("soc_ingest_retryable_failure");
        let reason = if utopia_core::is_deferred(error).is_some() {
            "deferred"
        } else {
            "failed"
        };
        tracing::debug!(receipt_id=%id, kb_id=%kb, %source_id, failure_code=code, status=reason,
            duration_ms=started.elapsed().as_millis(), "soc.materialization_failed");
        let _ = sqlx::query(
            "UPDATE soorin_ingestion_receipts SET failure_code=$2,updated_at=now() WHERE id=$1 AND status NOT IN ('bound','quarantined')",
        )
        .bind(id)
        .bind(code)
        .execute(&state.pool)
        .await;
    }
    let _ = sqlx::query("DELETE FROM soorin_ingestion_leases WHERE source_id=$1 AND owner=$2")
        .bind(source_id)
        .bind(owner)
        .execute(&state.pool)
        .await;
    if result.is_ok() {
        tracing::debug!(receipt_id=%id, kb_id=%kb, %source_id,
            duration_ms=started.elapsed().as_millis(), "soc.materialization_completed");
    }
    result
}

fn wait_for_dependency(code: &'static str) -> anyhow::Error {
    anyhow::Error::new(utopia_core::Deferred::new(std::time::Duration::from_secs(
        15,
    )))
    .context(code)
}

#[derive(sqlx::FromRow)]
struct FailedChild {
    document_id: Uuid,
    kind: String,
    failure_class: Option<String>,
}

// Only the failed prerequisite for this document matters. An unrelated
// enrichment delivery cannot repair a failed extract or prove it permanent.
async fn failed_child<'e>(
    executor: impl sqlx::Executor<'e, Database = sqlx::Postgres>,
    kb: Uuid,
    source: Uuid,
    external_key: &str,
) -> Result<Option<FailedChild>, sqlx::Error> {
    sqlx::query_as(
        "SELECT document_id,kind,failure_class FROM soorin_failed_document_dependencies
         WHERE kb_id=$1 AND source_id=$2 AND external_key=$3 AND NOT active",
    )
    .bind(kb)
    .bind(source)
    .bind(external_key)
    .fetch_optional(executor)
    .await
}

fn source_clock_advances(
    incoming: chrono::DateTime<chrono::Utc>,
    previous: Option<chrono::DateTime<chrono::Utc>>,
) -> bool {
    previous.is_none_or(|previous| incoming > previous)
}

async fn process_locked(
    state: &AppState,
    id: Uuid,
    kb: Uuid,
    source_id: Uuid,
    event: &Value,
    status: &str,
) -> anyhow::Result<()> {
    if matches!(status, "bound" | "quarantined") {
        return Ok(());
    }
    // Older queued receipts may predate stricter relation admission. Preserve
    // them for review instead of ignoring an unknown/invalid typed relation.
    if super::soc_event_validation::validate(event).is_err() {
        sqlx::query("UPDATE soorin_ingestion_receipts SET status='quarantined',failure_code='stored_event_requires_review',updated_at=now() WHERE id=$1")
            .bind(id).execute(&state.pool).await?;
        return Ok(());
    }
    // Serialize revisions of one record in admission order. A submitted version
    // must finish before its document is replaced. This also prevents a retry
    // from quarantining itself against a newer, partially submitted version.
    if status != "submitted" {
        let predecessor_terminal: Option<bool> = sqlx::query_scalar(
            "SELECT COALESCE(j.status='failed' AND j.failure_class='terminal', false) FROM soorin_ingestion_receipts r
             JOIN soorin_ingestion_receipts current ON current.id=$2
             LEFT JOIN jobs j ON j.id=r.job_id
             WHERE r.source_id=$1 AND r.source_key=current.source_key AND r.id<>$2
               AND r.status IN ('pending','registered','submitted')
               AND (r.status='submitted' OR (r.created_at,r.id)<(current.created_at,current.id))
             ORDER BY r.created_at,r.id LIMIT 1",
        )
        .bind(source_id)
        .bind(id)
        .fetch_optional(&state.pool)
        .await?;
        match predecessor_terminal {
            Some(true) => {
                return Err(anyhow::Error::new(utopia_core::Terminal)
                    .context("soc_revision_predecessor_failed"))
            }
            Some(false) => return Err(wait_for_dependency("soc_revision_predecessor_pending")),
            None => {}
        }
    }
    // Delivery order is not source order. Opaque revision IDs are identities,
    // not sortable clocks. Equal source clocks with changed content are ambiguous.
    let previous: Option<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar(
        "SELECT (payload->>'observed_at')::timestamptz FROM soorin_ingestion_receipts
         WHERE source_id=$1 AND source_key=(SELECT source_key FROM soorin_ingestion_receipts WHERE id=$2)
           AND id<>$2 AND status='bound'
         ORDER BY (payload->>'observed_at')::timestamptz DESC LIMIT 1",
    ).bind(source_id).bind(id).fetch_optional(&state.pool).await?;
    let observed = chrono::DateTime::parse_from_rfc3339(field(event, "observed_at")?)?.to_utc();
    if !source_clock_advances(observed, previous) {
        sqlx::query("UPDATE soorin_ingestion_receipts SET status='quarantined',failure_code='late_or_ambiguous_revision_retained_for_review',updated_at=now() WHERE id=$1").bind(id).execute(&state.pool).await?;
        return Ok(());
    }
    if status == "pending" {
        let event_time =
            chrono::DateTime::parse_from_rfc3339(field(event, "event_time")?)?.to_utc();
        for entity in event["entities"].as_array().unwrap() {
            for (authority_name, authority) in entity["source_identifiers"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.iter())
            {
                let authority_key = format!(
                    "authority-v1:{}",
                    serde_json::to_string(&json!([
                        authority_name,
                        authority,
                        entity.get("scope").unwrap_or(&Value::Null)
                    ]))?
                );
                let outcome = utopia_store::soorin_identity::register(
                    &state.pool,
                    utopia_store::soorin_identity::Registration {
                        kb_id: kb,
                        tenant_id: field(event, "tenant_id")?,
                        entity_type: field(entity, "entity_type")?,
                        source_system: field(event, "source_system")?,
                        source_instance: field(event, "source_instance")?,
                        source_identifier: &authority_key,
                        canonical_key: field(entity, "entity_id")?,
                        status: "active",
                        source_revision_id: event["source_revision_id"].as_str(),
                        observed_at: observed,
                        provenance: &json!({"receipt_id":id,"checksum":event["content_checksum"]}),
                    },
                )
                .await?;
                if matches!(
                    outcome,
                    utopia_store::soorin_identity::RegistrationOutcome::Conflict { .. }
                ) {
                    sqlx::query("UPDATE soorin_ingestion_receipts SET status='quarantined',failure_code='identity_conflict',updated_at=now() WHERE id=$1").bind(id).execute(&state.pool).await?;
                    return Ok(());
                }
                if let utopia_store::soorin_identity::RegistrationOutcome::Resolved {
                    identity_id,
                    ..
                } = outcome
                {
                    let provenance = json!({"receipt_id":id,"checksum":event["content_checksum"]});
                    let mut aliases = vec![field(entity, "normalized_value")?];
                    aliases.extend(
                        entity["aliases"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter_map(Value::as_str),
                    );
                    let mut seen = std::collections::HashSet::new();
                    for alias in aliases.into_iter().filter(|name| seen.insert(*name)) {
                        utopia_store::soorin_identity::record_alias(
                            &state.pool,
                            kb,
                            identity_id,
                            alias,
                            &alias.to_lowercase(),
                            Some(event_time),
                            None,
                            chrono::Utc::now(),
                            &provenance,
                        )
                        .await?;
                    }
                }
            }
        }
        sqlx::query(
            "UPDATE soorin_ingestion_receipts SET status='registered',updated_at=now() WHERE id=$1",
        )
        .bind(id)
        .execute(&state.pool)
        .await?;
    }
    let rendered = render(event)?;
    if status != "submitted" {
        let source = utopia_store::sources::get(&state.pool, source_id).await?;
        super::sources_routes::handle_statements_push(
            state,
            &source,
            &serde_json::to_vec(&rendered)?,
        )
        .await
        .map_err(|_| anyhow::anyhow!("soc_statements_submission_failed"))?;
        sqlx::query(
            "UPDATE soorin_ingestion_receipts SET status='submitted',updated_at=now() WHERE id=$1",
        )
        .bind(id)
        .execute(&state.pool)
        .await?;
    }
    let external_key = format!("statements:{}", field(&rendered, "external_id")?);
    if let Some(child) = failed_child(&state.pool, kb, source_id, &external_key).await? {
        if child.failure_class.as_deref() == Some("terminal") {
            return Err(anyhow::Error::new(utopia_core::Terminal).context("soc_document_failed"));
        }
        return Err(wait_for_dependency("soc_document_repair_required"));
    }
    let key = external_key;
    let expected_sha = receipt_digests(event, &rendered)?;
    let document_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM documents WHERE kb_id=$1 AND source_id=$2 AND external_key=$3
         AND deleted_at IS NULL AND status='ready' AND graph_status='done' AND sha256=ANY($4)",
    )
    .bind(kb)
    .bind(source_id)
    .bind(&key)
    .bind(&expected_sha)
    .fetch_optional(&state.pool)
    .await?;
    let Some(document_id) = document_id else {
        return Err(wait_for_dependency(
            "soc_materialization_pending; document pending",
        ));
    };
    let mut missing = false;
    let keys: Vec<&str> = event["entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["entity_id"].as_str())
        .collect();
    let identities:Vec<(Uuid,String)>=sqlx::query_as("SELECT id,canonical_key FROM soorin_canonical_identities WHERE kb_id=$1 AND canonical_key=ANY($2) AND utopia_entity_id IS NULL AND status='active'").bind(kb).bind(keys).fetch_all(&state.pool).await?;
    for (identity, key) in identities {
        let binding =
            utopia_store::resolution::inspect_curated_canonical(&state.pool, kb, &key).await?;
        if binding.conflict.is_some() {
            return Err(anyhow::Error::new(utopia_core::Terminal).context("soc_identity_conflict"));
        }
        if let Some(entity) = binding.entity_id {
            utopia_store::soorin_identity::link_utopia_entity(&state.pool, kb, identity, entity)
                .await?;
        } else {
            missing = true;
        }
    }
    if missing {
        return Err(wait_for_dependency(
            "soc_materialization_pending; identities pending",
        ));
    }
    // The diagnostic response cap must never bound authoritative proof.
    let expected = event["entities"]
        .as_array()
        .filter(|entities| !entities.is_empty() && entities.len() <= 128)
        .ok_or_else(|| anyhow::anyhow!("invalid_entity_count"))?;
    let entities = receipt_entities(&state.pool, kb, expected).await?;
    if entities.iter().any(|e| !e["identity_conflict"].is_null()) {
        return Err(anyhow::Error::new(utopia_core::Terminal).context("soc_identity_conflict"));
    }
    if entities.iter().any(|e| {
        e["entity_id"].is_null() || e["type_matches"] != true || e["authority_linked"] != true
    }) {
        return Err(wait_for_dependency(
            "soc_materialization_pending; entity types or authority links pending",
        ));
    }
    // Require each reviewed edge with evidence from this source's current
    // document version. The same query also powers receipt diagnostics.
    for relation in event["relations"].as_array().into_iter().flatten() {
        let detail = relation_status(&state.pool, kb, source_id, &key, relation, &entities).await?;
        if detail["binding"]["phrase_binding_status"] == "none"
            && detail["binding"]["decided_by"] == "person"
        {
            return Err(anyhow::Error::new(utopia_core::Terminal).context("soc_binding_rejected"));
        }
        if detail["binding"]["evidence_link_status"] != true {
            return Err(wait_for_dependency(
                "soc_materialization_pending; reviewed SOC relation not materialized",
            ));
        }
    }
    let updated = sqlx::query(
        "UPDATE soorin_ingestion_receipts SET status='bound',failure_code=NULL,updated_at=now()
         WHERE id=$1 AND kb_id=$5 AND source_id=$2 AND status='submitted' AND EXISTS (
             SELECT 1 FROM documents WHERE id=$6 AND kb_id=$5 AND source_id=$2 AND external_key=$3 AND sha256=ANY($4)
             AND deleted_at IS NULL AND status='ready' AND graph_status='done' FOR SHARE
         )",
    )
    .bind(id)
    .bind(source_id)
    .bind(&key)
    .bind(&expected_sha)
    .bind(kb)
    .bind(document_id)
    .execute(&state.pool)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(wait_for_dependency(
            "soc_materialization_pending; document changed",
        ));
    }
    tracing::debug!(receipt_id=%id, kb_id=%kb, %source_id, "soc.receipt_bound");
    Ok(())
}

#[derive(serde::Deserialize)]
pub struct ReceiptPage {
    acceptance_run: Option<Uuid>,
    before: Option<Uuid>,
    limit: Option<i64>,
}

/// Payload-free operator diagnostics, protected by KB administration.
pub async fn receipts(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(kb): Path<Uuid>,
    axum::extract::Query(page): axum::extract::Query<ReceiptPage>,
) -> ApiResult<Json<Value>> {
    utopia_store::access::require_kb(&state.pool, &user, kb, Role::Admin).await?;
    let limit = page.limit.unwrap_or(100);
    if !(1..=100).contains(&limit) {
        return Err(AppError::Validation("limit must be 1..100".into()).into());
    }
    let mut rows:Vec<Value> = sqlx::query_scalar("WITH page AS MATERIALIZED (
        SELECT id,created_at FROM soorin_ingestion_receipts WHERE kb_id=$1 AND ($4::uuid IS NULL OR acceptance_run=$4) AND
        ($2::uuid IS NULL OR (created_at,id)<(SELECT created_at,id FROM soorin_ingestion_receipts WHERE kb_id=$1 AND id=$2))
        ORDER BY created_at DESC,id DESC LIMIT $3)
        SELECT jsonb_build_object('receipt_id',r.id,'source_id',r.source_id,'status',r.status,'failure_code',r.failure_code,
        'created_at',r.created_at,'updated_at',r.updated_at,'job_id',r.job_id,'job_status',j.status,'attempts',j.attempts,
        'max_attempts',j.max_attempts,'delivery_state',v.delivery_state,'failure_class',v.failure_class,
        'age_seconds',extract(epoch from now()-r.created_at))
        FROM page p JOIN soorin_ingestion_receipts r ON r.id=p.id JOIN soorin_receipt_delivery v ON v.id=p.id
        LEFT JOIN jobs j ON j.id=r.job_id ORDER BY p.created_at DESC,p.id DESC")
        .bind(kb).bind(page.before).bind(limit+1).bind(page.acceptance_run).fetch_all(&state.pool).await?;
    let has_more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next = rows
        .last()
        .filter(|_| has_more)
        .map(|r| r["receipt_id"].clone());
    let counts:Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('status',status,'count',count(*)) FROM soorin_ingestion_receipts WHERE kb_id=$1 AND ($2::uuid IS NULL OR acceptance_run=$2) GROUP BY status ORDER BY status").bind(kb).bind(page.acceptance_run).fetch_all(&state.pool).await?;
    Ok(Json(
        json!({"schema_version":"soorin.ingestion-status.v1","counts":counts,"receipts":rows,"limit":limit,"next_cursor":next}),
    ))
}

/// Payload-free polling. No entity, relation, or evidence traversal.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadinessQuery {
    tenant_id: String,
    source_id: Uuid,
    receipt_id: Uuid,
    source_system: String,
    source_instance: String,
    alert_id: String,
}

#[derive(sqlx::FromRow)]
struct DocumentProof {
    id: Uuid,
    status: String,
    graph_status: String,
    matches_receipt: bool,
    version: Option<i32>,
    bound_version: Option<i32>,
    embed_model: Option<String>,
    embed_base_url: Option<String>,
    embed_dim: Option<i32>,
    vector_model: Option<String>,
    outcome: Option<String>,
    attempts: Option<i32>,
    charged_ms: Option<i64>,
}
impl DocumentProof {
    fn semantic(&self) -> bool {
        self.matches_receipt
            && self.embed_base_url.is_some()
            && self.embed_model.is_some()
            && self.vector_model.as_ref().is_some_and(|hash| {
                hash == &utopia_store::soorin_embeddings::fingerprint(
                    self.embed_base_url.as_deref(),
                    self.embed_model.as_deref(),
                    self.embed_dim,
                )
            })
    }
}

async fn document_proof(
    pool: &sqlx::PgPool,
    kb: Uuid,
    source: Uuid,
    receipt: Uuid,
    event: &Value,
    key: &str,
    rendered: &Value,
) -> anyhow::Result<Option<DocumentProof>> {
    Ok(sqlx::query_as(
        "SELECT d.id,d.status,d.graph_status,d.sha256=ANY($4) AS matches_receipt,v.version,
          CASE WHEN d.status='ready' AND d.graph_status='done' AND d.sha256=ANY($4)
           AND r.status='bound' AND r.source_key=$6 AND r.checksum=$7 AND r.acceptance_run IS NULL
           THEN v.version END AS bound_version,
          l.embed_base_url,l.embed_model,l.embed_dim,w.outcome,w.attempts,w.charged_ms,
          (SELECT CASE WHEN count(DISTINCT c.embedding_model)=1 AND bool_and(
            c.embedding_model IS NOT NULL AND c.embedding IS NOT NULL AND vector_norm(c.embedding)>0
            AND (l.embed_dim IS NULL OR vector_dims(c.embedding)=l.embed_dim)
            AND c.doc_version=v.version AND v.version IS NOT NULL)
           THEN min(c.embedding_model) END FROM chunks c
           WHERE c.document_id=d.id AND c.superseded_at IS NULL) AS vector_model
         FROM documents d JOIN soorin_ingestion_receipts r ON r.kb_id=d.kb_id AND r.source_id=d.source_id
         JOIN knowledge_bases k ON k.id=d.kb_id LEFT JOIN llm_settings l ON l.workspace_id=k.workspace_id
         CROSS JOIN LATERAL (SELECT max(version) AS version FROM document_versions WHERE document_id=d.id) v
         LEFT JOIN soorin_soc_embedding_work w ON w.document_id=d.id AND w.version=v.version
         WHERE d.kb_id=$1 AND d.source_id=$2 AND d.external_key=$3 AND d.deleted_at IS NULL AND r.id=$5")
        .bind(kb).bind(source).bind(key).bind(receipt_digests(event,rendered)?).bind(receipt)
        .bind(source_key(event)?).bind(field(event,"content_checksum")?).fetch_optional(pool).await?)
}

/// Current observations only. A receipt-status PAT cannot resolve graph identities.
pub async fn readiness(
    State(state): State<AppState>,
    reader: super::documents_routes::DocumentReader,
    Path(kb): Path<Uuid>,
    Json(q): Json<ReadinessQuery>,
) -> ApiResult<Json<Value>> {
    super::documents_routes::require_reader_kb(&state, &reader, kb).await?;
    let (event, status, delivery): (Value, String, String) = sqlx::query_as(
        "SELECT r.payload,r.status,v.delivery_state FROM soorin_ingestion_receipts r
         JOIN soorin_receipt_delivery v USING(kb_id,id)
         WHERE r.kb_id=$1 AND r.source_id=$2 AND r.id=$3 AND r.acceptance_run IS NULL",
    )
    .bind(kb)
    .bind(q.source_id)
    .bind(q.receipt_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(AppError::NotFound)?;
    if event["tenant_id"] != q.tenant_id
        || event["source_system"] != q.source_system
        || event["source_instance"] != q.source_instance
        || event["source_record_id"] != q.alert_id
        || event["event_type"] != "security_alert"
    {
        return Err(AppError::NotFound.into());
    }
    let query = serde_json::from_value(
        json!({"tenant_id":q.tenant_id,"source_system":q.source_system,
        "source_instance":q.source_instance,"entity_type":"SecurityAlert",
        "authority_name":"soc_alert_row_id","source_identifier":q.alert_id}),
    )
    .map_err(|_| AppError::NotFound)?;
    let Json(identity) =
        super::soc_knowledge::resolve(State(state.clone()), reader, Path(kb), Json(query)).await?;
    // Pending probes still pass through scoped resolution for ambiguity and access.
    // Read one document snapshot for the receipt proof and optional vector coverage.
    let doc = if status == "bound" {
        let rendered = render(&event)?;
        let key = format!("statements:{}", field(&rendered, "external_id")?);
        document_proof(
            &state.pool,
            kb,
            q.source_id,
            q.receipt_id,
            &event,
            &key,
            &rendered,
        )
        .await?
    } else {
        None
    };
    let version = doc.as_ref().and_then(|d| d.bound_version);
    let root = &identity["candidates"][0]["entity_id"];
    let reason = match delivery.as_str() {
        "terminal_failure" | "quarantined" => "quarantined",
        "failed_recoverable" | "retryable_failure" => "recoverable",
        _ if identity["status"] == "ambiguous" => "ambiguous",
        _ if status != "bound" => "pending",
        _ if doc.as_ref().is_none_or(|d| !d.matches_receipt) => "superseded",
        _ if version.is_none() || identity["status"] != "resolved" || !root.is_string() => {
            "incomplete"
        }
        _ => "ready",
    };
    Ok(Json(
        json!({"schema_version":"soorin.alert-readiness.v1","knowledge_base_id":kb,
        "tenant_id":q.tenant_id,"source_id":q.source_id,"receipt_id":q.receipt_id,
        "status":reason,"document_version":version,"graph_ready":reason=="ready",
        "root_id":if reason=="ready"{root.clone()}else{Value::Null},
        "semantic_index_ready":version.is_some() && doc.as_ref().is_some_and(DocumentProof::semantic), "typed_facts_ready":null,
        "observed_at":chrono::Utc::now()}),
    ))
}

pub async fn status(
    State(state): State<AppState>,
    reader: super::documents_routes::DocumentReader,
    Path((kb, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    if reader.pat.is_some()
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM soorin_workspace_kbs WHERE kb_id=$1 AND NOT active)",
        )
        .bind(kb)
        .fetch_one(&state.pool)
        .await?
    {
        return Err(AppError::NotFound.into());
    }
    let role = match reader.pat {
        Some(ref pat) if pat.receipt_only() && pat.covers(kb) => Role::Viewer,
        Some(_) => return Err(AppError::Forbidden.into()),
        None => Role::Admin,
    };
    utopia_store::access::require_kb(&state.pool, &reader.user, kb, role).await?;
    let row = sqlx::query_scalar("SELECT jsonb_build_object('receipt_id',r.id,'status',r.status,
        'source_id',r.source_id,'job_id',r.job_id,'failure_code',r.failure_code,'delivery_state',v.delivery_state,'updated_at',r.updated_at)
        FROM soorin_ingestion_receipts r JOIN soorin_receipt_delivery v USING(id,kb_id) WHERE r.id=$1 AND r.kb_id=$2")
        .bind(id).bind(kb).fetch_optional(&state.pool).await?.ok_or(AppError::NotFound)?;
    Ok(Json(row))
}

pub async fn summary(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path(kb): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    utopia_store::access::require_kb(&state.pool, &user, kb, Role::Admin).await?;
    let rows: Vec<Value> = sqlx::query_scalar("SELECT jsonb_build_object('status',r.status,'delivery_state',v.delivery_state,
        'failure_class',v.failure_class,'count',count(*),'oldest_age_seconds',extract(epoch from now()-min(r.created_at)))
        FROM soorin_ingestion_receipts r JOIN soorin_receipt_delivery v USING(id,kb_id) WHERE r.kb_id=$1 GROUP BY r.status,v.delivery_state,v.failure_class")
        .bind(kb).fetch_all(&state.pool).await?;
    Ok(Json(json!({"groups":rows})))
}

async fn receipt_entities(
    pool: &sqlx::PgPool,
    kb: Uuid,
    expected_entities: &[Value],
) -> anyhow::Result<Vec<Value>> {
    let types = utopia_store::graph::entity_types(pool, kb).await?;
    let mut rows = Vec::new();
    for expected in expected_entities {
        let key = field(expected, "entity_id")?;
        let binding = utopia_store::resolution::inspect_curated_canonical(pool, kb, key).await?;
        let kind = field(expected, "entity_type")?;
        let expected_key = utopia_store::resolution::reviewed_soc_type_key(kind);
        let expected_type = types
            .iter()
            .find(|t| Some(t.key.as_str()) == expected_key.as_deref());
        let actual: Option<(Option<Uuid>, String)> = sqlx::query_as("SELECT type_id,type_source FROM entities WHERE kb_id=$1 AND id=$2 AND merged_into IS NULL")
            .bind(kb).bind(binding.entity_id).fetch_optional(pool).await?;
        let actual_type = actual.as_ref().and_then(|(id, _)| *id);
        let actual_class = types.iter().find(|t| Some(t.id) == actual_type);
        let conflict = binding.conflict.or_else(|| {
            if binding.identity_type.as_deref().is_some_and(|value| {
                utopia_store::resolution::reviewed_soc_type_key(value) != expected_key
            }) {
                Some("authority_type_conflict")
            } else if actual_type.is_some() && actual_type != expected_type.map(|t| t.id) {
                Some("type_conflict")
            } else if actual
                .as_ref()
                .is_some_and(|(id, source)| id.is_none() && source == "human")
            {
                Some("human_type_unset")
            } else {
                None
            }
        });
        let authoritative = expected["source_identifiers"]
            .as_object()
            .is_some_and(|m| !m.is_empty());
        rows.push(json!({"canonical_key":key,"expected_type":kind,
            "entity_id":if conflict.is_none() {binding.entity_id} else {None},
            "type_key":actual_class.map(|t| &t.key),"type_label":actual_class.map(|t| &t.label),
            "type_matches":actual_type.is_some() && actual_type == expected_type.map(|t| t.id),
            "authority_linked":conflict.is_none() && (!authoritative || (binding.identity_id.is_some() && binding.linked_entity_id.is_some() && binding.linked_entity_id==binding.entity_id)),
            "identity_conflict":conflict,"candidate_count":binding.candidate_count,
            "candidate_ids":binding.candidate_ids,"candidates_truncated":binding.candidates_truncated,
            "linked_entity_id":binding.linked_entity_id}));
    }
    Ok(rows)
}

fn reviewed_relation_key(relation: &Value) -> anyhow::Result<String> {
    let ontology = crate::soc_alignment::vocabulary();
    let token = |value: &str| {
        value
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    ontology["relation_types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| {
            token(row["key"].as_str().unwrap())
                == token(relation["relation_type"].as_str().unwrap_or_default())
        })
        .and_then(|row| row["key"].as_str())
        .map(String::from)
        .ok_or_else(|| anyhow::anyhow!("soc_relation_type_unknown"))
}

async fn relation_status(
    pool: &sqlx::PgPool,
    kb: Uuid,
    source: Uuid,
    external_key: &str,
    relation: &Value,
    entities: &[Value],
) -> anyhow::Result<Value> {
    let predicate = reviewed_relation_key(relation)?;
    let phrase = field(relation, "relation_type")?
        .to_lowercase()
        .replace('_', " ");
    let endpoint = |key: &str| {
        entities
            .iter()
            .find(|e| e["canonical_key"].as_str() == Some(key))
    };
    let subject = endpoint(field(relation, "subject_entity_id")?);
    let object = endpoint(field(relation, "object_entity_id")?);
    let id = |row: Option<&Value>| {
        row.and_then(|e| e["entity_id"].as_str())
            .and_then(|value| value.parse::<Uuid>().ok())
    };
    let detail: Value = sqlx::query_scalar(
        "SELECT jsonb_build_object('expected_relation_key',$4::text,'source_phrase',$5::text,
          'subject_canonical_key',$8::text,'object_canonical_key',$9::text,
          'subject_entity_id',s.id,'object_entity_id',o.id,'subject_type',st.key,'object_type',ot.key,
          'type_binding_status',CASE WHEN s.type_id IS NOT NULL AND o.type_id IS NOT NULL THEN 'bound' ELSE 'pending' END,
          'phrase_binding_status',COALESCE(pb.status,'missing'),'decided_by',pb.decided_by,
          'binding_relation_key',bp.key,'direction',pb.direction,
          'document_id',d.id,'document_version',(SELECT COALESCE(MAX(version),1) FROM document_versions WHERE document_id=d.id),
          'evidence_link_status',EXISTS(SELECT 1 FROM facts f
              JOIN relation_types rt ON rt.id=f.predicate_id JOIN fact_evidence fe ON fe.fact_id=f.id
              WHERE f.kb_id=$1 AND f.layer='typed' AND f.subject_id=s.id AND f.object_id=o.id
                AND rt.key=$4 AND f.invalidated_at IS NULL AND fe.document_id=d.id
                AND fe.doc_version=(SELECT COALESCE(MAX(version),1) FROM document_versions WHERE document_id=d.id)))
         FROM (SELECT 1) singleton
         LEFT JOIN documents d ON d.kb_id=$1 AND d.source_id=$6 AND d.external_key=$7 AND d.deleted_at IS NULL
         LEFT JOIN entities s ON s.kb_id=$1 AND s.id=$2 AND s.merged_into IS NULL
         LEFT JOIN entities o ON o.kb_id=$1 AND o.id=$3 AND o.merged_into IS NULL
         LEFT JOIN entity_types st ON st.id=s.type_id LEFT JOIN entity_types ot ON ot.id=o.type_id
         LEFT JOIN phrase_bindings pb ON pb.kb_id=$1 AND pb.phrase=$5
            AND pb.subject_type_id=s.type_id AND pb.object_type_id=o.type_id AND NOT pb.object_is_value
         LEFT JOIN relation_types bp ON bp.id=pb.relation_type_id LIMIT 1"
    ).bind(kb).bind(id(subject)).bind(id(object))
        .bind(&predicate).bind(&phrase).bind(source).bind(external_key)
        .bind(relation["subject_entity_id"].as_str()).bind(relation["object_entity_id"].as_str()).fetch_one(pool).await?;
    Ok(json!({"expected_relation_key":predicate,"source_phrase":phrase,"binding":detail}))
}

/// A historical bound status alone does not establish that the current
/// document still represents these frozen source bytes.
pub(super) async fn current_bound_version(
    pool: &sqlx::PgPool,
    source: Uuid,
    receipt: Uuid,
    event: &Value,
) -> anyhow::Result<Option<i32>> {
    let rendered = render(event)?;
    let external = format!("statements:{}", field(&rendered, "external_id")?);
    Ok(sqlx::query_scalar(
        "SELECT max(v.version) FROM soorin_ingestion_receipts r
         JOIN documents d ON d.kb_id=r.kb_id AND d.source_id=r.source_id
         JOIN document_versions v ON v.document_id=d.id
         WHERE r.id=$1 AND r.source_id=$2 AND r.status='bound' AND r.acceptance_run IS NULL
           AND r.source_key=$3 AND r.checksum=$4 AND d.external_key=$5 AND d.sha256=ANY($6)
           AND d.deleted_at IS NULL AND d.status='ready' AND d.graph_status='done'",
    )
    .bind(receipt)
    .bind(source)
    .bind(source_key(event)?)
    .bind(field(event, "content_checksum")?)
    .bind(external)
    .bind(receipt_digests(event, &rendered)?)
    .fetch_one(pool)
    .await?)
}

// A V1 submission can still be in flight on upgrade. Both alternatives
// are derived from the same immutable receipt, never a caller-provided digest.
fn receipt_digests(event: &Value, rendered: &Value) -> anyhow::Result<Vec<String>> {
    let mut hashes = vec![rendered_checksum(rendered)?];
    if attachments(event) {
        hashes.push(rendered_checksum(&render_profile(event, false)?)?);
    }
    Ok(hashes)
}

fn rendered_checksum(rendered: &Value) -> anyhow::Result<String> {
    super::sources_routes::statements_document_checksum(&serde_json::to_vec(rendered)?)
        .map_err(anyhow::Error::msg)?
        .ok_or_else(|| anyhow::anyhow!("soc_statements_document_missing"))
}

fn current_readiness(
    document: Option<&Value>,
    entities: &[Value],
    relations: &[Value],
    unsupported: usize,
    status: &str,
    entities_truncated: bool,
    relations_truncated: bool,
) -> Value {
    let current = document.filter(|d| d["matches_receipt"] == true);
    let document_ready = current.is_some_and(|d| d["status"] == "ready");
    let identity_ready = !entities_truncated
        && !entities.is_empty()
        && entities.iter().all(|e| {
            !e["entity_id"].is_null()
                && e["identity_conflict"].is_null()
                && e["authority_linked"] == true
        });
    let graph = document_ready && current.is_some_and(|d| d["graph_status"] == "done");
    json!({
        "admitted": true,
        "document_ready": document_ready,
        "identity_ready": identity_ready,
        "graph_extracted": graph,
        "typed_facts_ready": graph && identity_ready && !relations_truncated && unsupported == 0 &&
          entities.iter().all(|e| e["type_matches"] == true) &&
          relations.iter().all(|r| r["binding"]["evidence_link_status"] == true),
        "semantic_index_ready": document_ready && current.is_some_and(|d| d["all_chunks_embedded"] == true),
        "receipt_verified": status == "bound",
        "diagnostics_complete": !entities_truncated && !relations_truncated,
    })
}

/// A bounded, payload-free explanation of one receipt's graph dependencies.
pub async fn diagnostics(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path((kb, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    utopia_store::access::require_kb(&state.pool, &user, kb, Role::Admin).await?;
    let (source, event, status, failure): (Uuid, Value, String, Option<String>) = sqlx::query_as(
        "SELECT source_id,payload,status,failure_code FROM soorin_ingestion_receipts WHERE kb_id=$1 AND id=$2"
    ).bind(kb).bind(id).fetch_optional(&state.pool).await?.ok_or(AppError::NotFound)?;
    let rendered = render(&event)?;
    let key = format!("statements:{}", field(&rendered, "external_id")?);
    let document=document_proof(&state.pool,kb,source,id,&event,&key,&rendered).await?.map(|d|json!({
        "document_id":d.id,"status":d.status,"graph_status":d.graph_status,"matches_receipt":d.matches_receipt,
        "document_version":d.version.unwrap_or(1),"all_chunks_embedded":d.semantic(),
        "embedding_outcome":d.outcome,"embedding_attempts":d.attempts,"embedding_charged_ms":d.charged_ms
    }));
    let delivery: String = sqlx::query_scalar(
        "SELECT delivery_state FROM soorin_receipt_delivery WHERE kb_id=$1 AND id=$2",
    )
    .bind(kb)
    .bind(id)
    .fetch_one(&state.pool)
    .await?;
    let expected = event["entities"].as_array().map_or(&[][..], Vec::as_slice);
    let entities = receipt_entities(&state.pool, kb, &expected[..expected.len().min(128)]).await?;
    let jobs: Vec<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object('job_id',id,'kind',kind,'status',status,'attempts',attempts,
          'max_attempts',max_attempts,'run_at',run_at,'updated_at',updated_at,
          'failure_class',failure_class,'deferred_since',payload->'deferred_since',
           'deferred_wait_secs',payload->'deferred_wait_secs') FROM jobs
         WHERE payload->>'receipt_id'=$1 OR (payload->>'kb_id'=$2 AND kind IN ('align_types','align_phrases','materialize_typed'))
         OR payload->>'document_id'=$3 ORDER BY id DESC LIMIT 30"
    ).bind(id.to_string()).bind(kb.to_string())
        .bind(document.as_ref().and_then(|d| d["document_id"].as_str()))
        .fetch_all(&state.pool).await?;
    let entities_truncated = event["entities"]
        .as_array()
        .is_some_and(|rows| rows.len() > 128);
    let relations_truncated = event["relations"]
        .as_array()
        .is_some_and(|rows| rows.len() > 512);
    let mut relations = Vec::new();
    let mut unsupported_relations = 0usize;
    for relation in event["relations"]
        .as_array()
        .into_iter()
        .flatten()
        .take(512)
    {
        if reviewed_relation_key(relation).is_err() {
            unsupported_relations += 1;
            continue;
        }
        relations.push(relation_status(&state.pool, kb, source, &key, relation, &entities).await?);
    }
    Ok(Json(
        json!({"schema_version":"soorin.receipt-diagnostics.v1","receipt_id":id,
        "source_id":source,"source_scope":{"tenant_id":event["tenant_id"],"source_system":event["source_system"],"source_instance":event["source_instance"]},
        "status":status,"delivery_state":delivery,"failure_code":failure,"document":document,"evidence_view":"current_document_version",
        "readiness":current_readiness(document.as_ref(), &entities, &relations, unsupported_relations, &status, entities_truncated, relations_truncated),
        "entities":entities,"relations":relations,"unsupported_relation_count":unsupported_relations,
        "jobs":jobs,"job_limit":30,"relation_limit":512,
        "relations_truncated":relations_truncated,
        "entities_truncated":entities_truncated}),
    ))
}

pub async fn retry(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path((kb, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Value>> {
    utopia_store::access::require_kb(&state.pool, &user, kb, Role::Admin).await?;
    let mut tx = state.pool.begin().await?;
    let row: Option<(String, Option<i64>, Uuid, Value)> = sqlx::query_as(
        "SELECT status,job_id,source_id,payload FROM soorin_ingestion_receipts WHERE kb_id=$1 AND id=$2 FOR UPDATE",
    )
    .bind(kb)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (status, previous, source, event) = row.ok_or(AppError::NotFound)?;
    if matches!(status.as_str(), "bound" | "quarantined") {
        return Err(AppError::Conflict(
            "receipt is terminal; quarantine requires identity/revision review".into(),
        )
        .into());
    }
    if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM jobs WHERE id=$1 AND status='failed' AND failure_class='terminal')")
        .bind(previous).fetch_one(&mut *tx).await? {
        return Err(AppError::Conflict("terminal receipt requires administrator review".into()).into());
    }
    if status == "submitted" {
        let rendered = render(&event)?;
        let key = format!("statements:{}", field(&rendered, "external_id")?);
        if let Some(child) = failed_child(&mut *tx, kb, source, &key).await? {
            if child.failure_class.as_deref() == Some("terminal") {
                return Err(
                    AppError::Conflict("repair terminal document dependency first".into()).into(),
                );
            }
            utopia_store::jobs::enqueue_unless_queued_tx(
                &mut tx,
                &child.kind,
                json!({"document_id": child.document_id}),
            )
            .await?;
        }
    }
    let pending: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM jobs WHERE id=$1 AND status IN ('queued','running'))",
    )
    .bind(previous)
    .fetch_one(&mut *tx)
    .await?;
    let job = if pending {
        previous.unwrap()
    } else {
        utopia_store::jobs::enqueue_with_max_attempts_tx(
            &mut tx,
            "soc_ingest",
            json!({"receipt_id":id,"kb_id":kb,"source_id":source}),
            5,
        )
        .await?
    };
    sqlx::query("UPDATE soorin_ingestion_receipts SET job_id=$2,failure_code=NULL,updated_at=now() WHERE id=$1").bind(id).bind(job).execute(&mut *tx).await?;
    tx.commit().await?;
    utopia_store::audit::record(
        &state.pool,
        Some(kb),
        user.id,
        "soc.receipt_retried",
        "receipt",
        Some(id),
        json!({"job_id":job}),
    )
    .await?;
    Ok(Json(json!({"receipt_id":id,"job_id":job})))
}

#[cfg(test)]
mod rendering_tests {
    use super::*;
    #[test]
    fn revision_order_uses_source_clock_not_delivery_or_offset_spelling() {
        let instant = |value: &str| {
            chrono::DateTime::parse_from_rfc3339(value)
                .unwrap()
                .to_utc()
        };
        let previous = instant("2026-11-05T10:00:00Z");
        assert!(source_clock_advances(previous, None));
        assert!(!source_clock_advances(
            instant("2026-11-05T13:30:00+03:30"),
            Some(previous)
        ));
        assert!(!source_clock_advances(
            instant("2026-11-05T09:59:59Z"),
            Some(previous)
        ));
        assert!(source_clock_advances(
            instant("2026-11-05T10:00:01Z"),
            Some(previous)
        ));
    }
    #[test]
    fn derived_receipt_metadata_uses_the_event_decision_anchor() {
        let event = json!({
            "curated_payload_version": "agentic-soc.triage-result.v1",
            "source_record_id": "decision-b",
            "tenant_id": "blue",
            "source_system": "splunk",
            "source_instance": "fixture",
            "entities": [
                {"entity_id":"previous","entity_type":"TriageDecision","source_identifiers":{"soc_decision_id":"decision-a"}},
                {"entity_id":"alert","entity_type":"SecurityAlert"},
                {"entity_id":"current","entity_type":"TriageDecision","source_identifiers":{"soc_decision_id":"decision-b"}}
            ]
        });
        let rendered = render(&event).unwrap();
        let metadata = rendered["s"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row[2] == "has source record id")
            .unwrap();
        assert_eq!(metadata[1], "current");
    }

    #[test]
    fn readiness_requires_current_graph_proof_independently_of_vectors() {
        let entity = json!({"entity_id":"fixture","type_matches":true,"authority_linked":true});
        let relation = json!({"binding":{"evidence_link_status":true}});
        let mut doc = json!({"status":"ready","graph_status":"done","matches_receipt":true,"all_chunks_embedded":false});
        let check = |doc: &Value, relations: &[Value]| {
            super::current_readiness(
                Some(doc),
                std::slice::from_ref(&entity),
                relations,
                0,
                "bound",
                false,
                false,
            )
        };
        let ready = check(&doc, std::slice::from_ref(&relation));
        assert_eq!(ready["typed_facts_ready"], true);
        assert_eq!(ready["semantic_index_ready"], false);
        assert_eq!(
            check(&doc, &[json!({"binding":{"evidence_link_status":false}})])["typed_facts_ready"],
            false
        );
        doc["matches_receipt"] = json!(false);
        let superseded = check(&doc, &[relation]);
        assert_eq!(superseded["graph_extracted"], false);
        assert_eq!(superseded["receipt_verified"], true);
    }

    #[test]
    fn truncated_diagnostics_do_not_assert_complete_readiness() {
        let doc = json!({"status":"ready","graph_status":"done","matches_receipt":true,"all_chunks_embedded":true});
        let entities = [json!({"entity_id":"fixture","type_matches":true,"authority_linked":true})];
        let relations = [json!({"binding":{"evidence_link_status":true}})];
        for (entities_truncated, relations_truncated) in [(true, false), (false, true)] {
            let ready = super::current_readiness(
                Some(&doc),
                &entities,
                &relations,
                0,
                "bound",
                entities_truncated,
                relations_truncated,
            );
            assert_eq!(ready["diagnostics_complete"], false);
            assert_eq!(ready["typed_facts_ready"], false);
            assert_eq!(ready["identity_ready"], !entities_truncated);
            assert_eq!(ready["receipt_verified"], true);
            assert_eq!(ready["semantic_index_ready"], true);
        }
    }

    #[test]
    fn a_case_document_revision_replaces_the_same_key_with_distinct_content() {
        let mut event = json!({
            "curated_payload_version": "agentic-soc.case-record.v1",
            "source_record_id": "case:0",
            "event_type": "soc_case",
            "tenant_id": "blue",
            "source_system": "splunk",
            "source_instance": "fixture",
            "event_time": "2026-11-30T10:00:00Z",
            "content_checksum": "first",
            "attributes": {},
            "evidence": [],
            "entities": [{"entity_id":"case","entity_type":"SOCCase","normalized_value":"case"}]
        });
        let first = render(&event).unwrap();
        event["event_time"] = json!("2026-11-30T11:00:00Z");
        event["content_checksum"] = json!("second");
        let second = render(&event).unwrap();
        assert_eq!(first["external_id"], second["external_id"]);
        let checksum = |document: &Value| {
            super::super::sources_routes::statements_document_checksum(
                &serde_json::to_vec(document).unwrap(),
            )
            .unwrap()
            .unwrap()
        };
        assert_ne!(checksum(&first), checksum(&second));
    }

    #[test]
    fn asserted_fact_is_not_relabelled_as_observed() {
        let mut event: Value = serde_json::from_str::<Value>(include_str!(
            "../../../../soorin/tests/fixtures/soc_canonical_minimal_v1.json"
        ))
        .unwrap()["event"]
            .clone();
        event["facts"] = json!([{"subject_entity_id":event["entities"][0]["entity_id"],"predicate":"analyst verdict","object_value":"needs_review","confidence_category":"asserted","evidence_ids":[]}]);
        let rendered = render(&event).unwrap();
        let fact = rendered["s"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row[2] == "analyst verdict")
            .unwrap();
        assert_eq!(fact[5]["confidence_category"], "asserted");
    }
}

#[cfg(test)]
mod curated_source_proof_tests {
    use super::{
        curated_source_proof, json, receipt_digests, render_profile, rendered_checksum, Value,
    };

    #[test]
    fn curated_python_candidate_passes_native_validation_and_rendering() -> anyhow::Result<()> {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../soorin/tests/fixtures/soc_e2e_scenarios_v1.json"
        ))?;
        let row = &fixture["records"][0];
        let mut record = row["raw_record"].clone();
        record["llm_payload"] = row["llm_payload"].clone();
        record["src_ip"] = json!("192.0.2.10");
        record["dst_ip"] = json!("192.0.2.20");
        let body = json!({"profile":"agentic-soc.splunk-curated.v1", "record":record});
        let transport = json!({
            "http_body":body.to_string(),
            "scope":{"tenant_id":row["tenant_id"],"source_system":"splunk","source_instance":row["source_instance"]}
        });
        let mut child = Command::new("python3")
            .args(["-S", "-m", "soorin.ops.http_adapter"])
            .env(
                "PYTHONPATH",
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
            )
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&transport)?)?;
        let result = child.wait_with_output()?;
        assert!(result.status.success());
        let response: serde_json::Value = serde_json::from_slice(&result.stdout)?;
        let event = &response["canonical_event"];
        super::validate(event)?;
        assert!(curated_source_proof(event).is_some());
        let native = super::render(event)?;
        let legacy = render_profile(event, false)?;
        let evidence = event["evidence"].as_array().unwrap();
        assert_eq!(
            native["e"].as_array().unwrap().len(),
            event["entities"].as_array().unwrap().len()
        );
        assert_eq!(
            legacy["s"].as_array().unwrap().len(),
            native["s"].as_array().unwrap().len() + 2 * evidence.len()
        );
        assert_eq!(legacy["external_id"], native["external_id"]);
        assert_eq!(
            receipt_digests(event, &native)?,
            vec![rendered_checksum(&native)?, rendered_checksum(&legacy)?]
        );
        let manifest = native["s"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r[2] == "has evidence manifest")
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(manifest[4].as_str().unwrap())?,
            event["evidence"]
        );
        let relations = native["s"].as_array().unwrap();
        for (predicate, field) in [
            ("originated from", "raw_record.src_ip"),
            ("destination address", "raw_record.dst_ip"),
            ("involves user", "llm_payload.alert_fields.user"),
        ] {
            let row = relations
                .iter()
                .find(|row| row[2] == predicate)
                .expect(predicate);
            let cites: Vec<String> =
                serde_json::from_str(row[5]["evidence_ids"].as_str().unwrap())?;
            assert!(event["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|evidence| evidence["field_path"] == field
                    && cites.iter().any(|id| evidence["evidence_id"] == *id)));
        }
        Ok(())
    }

    #[test]
    fn only_a_matching_record_digest_can_be_used_as_replay_proof() {
        let digest = "a".repeat(64);
        let mut event = json!({
            "source_system": "splunk", "source_instance": "synthetic-a",
            "source_record_id": "alert-1", "source_revision_id": "revision-1",
            "curated_payload_version": "agentic-soc.splunk.llm-payload.v1",
            "evidence": [{
                "evidence_id":"splunk:alert-1", "source_record_id":"alert-1",
                "source_system":"splunk", "source_instance":"synthetic-a",
                "source_revision_id":"revision-1", "field_path":"llm_payload", "checksum":digest
            }]
        });
        let proof = curated_source_proof(&event).expect("record proof");
        assert_eq!(proof[0]["checksum"], digest);
        let mut wrong = event.clone();
        wrong["evidence"][0]["field_path"] = json!("llm_payload.src_ip");
        assert!(curated_source_proof(&wrong).is_none());
        wrong = event.clone();
        wrong["evidence"][0]["source_instance"] = json!("synthetic-b");
        assert!(curated_source_proof(&wrong).is_none());
        wrong = event.clone();
        wrong["evidence"][0]["source_revision_id"] = json!("revision-2");
        assert!(curated_source_proof(&wrong).is_none());
        event["curated_payload_version"] = json!("agentic-soc.triage-result.v1");
        assert!(curated_source_proof(&event).is_none());
    }
}
