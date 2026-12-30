//! Transactional, identity-based provisioning by the explicitly configured SOC principal.
use crate::{
    auth::AuthUser,
    error::{ApiErr, ApiResult},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use utopia_core::{models::Role, AppError};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    name: String,
    existing: Option<Legacy>,
    active: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Legacy {
    kb_id: Uuid,
    source_id: Uuid,
    tenant_id: String,
    source_system: String,
    source_instance: String,
    connector_id: Option<Uuid>,
}

fn authorized(user: Uuid) -> bool {
    std::env::var("UTOPIA_SOC_PROVISIONER_USER_ID")
        .ok()
        .and_then(|v| Uuid::parse_str(&v).ok())
        == Some(user)
}

/// Atomically creates the restricted KB, owner relation, and reviewed ontology.
/// A lost response is recovered by repeating the same immutable workspace identity.
pub async fn workspace(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path((workspace, soc)): Path<(Uuid, Uuid)>,
    Json(req): Json<Request>,
) -> ApiResult<Json<Value>> {
    if !authorized(user.id) {
        return Err(AppError::Forbidden.into());
    }
    utopia_store::workspaces::require_role(&state.pool, user.id, workspace, Role::Admin).await?;
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > 64 {
        return Err(AppError::Validation("invalid workspace name".into()).into());
    }
    let mut tx = state.pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
        .bind(soc.to_string())
        .execute(&mut *tx)
        .await?;
    let found: Option<(Uuid,Uuid)> = sqlx::query_as("SELECT w.kb_id,k.workspace_id FROM soorin_workspace_kbs w JOIN knowledge_bases k ON k.id=w.kb_id WHERE w.soc_workspace=$1")
        .bind(soc).fetch_optional(&mut *tx).await?;
    let kb = if let Some((kb, owner)) = found {
        if req.existing.as_ref().is_some_and(|e| e.kb_id != kb) || owner != workspace {
            return Err(AppError::CodedConflict {
                code: "workspace_ownership_conflict",
                message: "workspace ownership conflict".into(),
            }
            .into());
        }
        utopia_store::access::require_kb(&state.pool, &user, kb, Role::Admin).await?;
        sqlx::query("UPDATE soorin_workspace_kbs SET active=$2 WHERE kb_id=$1")
            .bind(kb)
            .bind(req.active.unwrap_or(true))
            .execute(&mut *tx)
            .await?;
        kb
    } else if req.active == Some(false) {
        return Err(AppError::NotFound.into());
    } else if let Some(existing) = &req.existing {
        // Demand the exact historical scope and authorized KB. Never adopt by name.
        utopia_store::access::require_kb(&state.pool, &user, existing.kb_id, Role::Admin).await?;
        let mapped:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM soorin_kb_tenants k JOIN knowledge_bases b ON b.id=k.kb_id JOIN sources s ON s.kb_id=b.id WHERE k.kb_id=$1 AND b.workspace_id=$2 AND s.id=$3 AND k.tenant_id=$4 AND k.source_system=$5 AND k.source_instance=$6 AND s.kind='statements')")
            .bind(existing.kb_id).bind(workspace).bind(existing.source_id).bind(&existing.tenant_id).bind(&existing.source_system).bind(&existing.source_instance).fetch_one(&mut *tx).await?;
        let others: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sources WHERE kb_id=$1 AND id<>$2 AND kind='statements')",
        )
        .bind(existing.kb_id)
        .bind(existing.source_id)
        .fetch_one(&mut *tx)
        .await?;
        if !mapped || others || existing.source_system != "splunk" {
            return Err(AppError::CodedConflict {
                code: "legacy_authority_conflict",
                message: "legacy authority requires reconciliation".into(),
            }
            .into());
        }
        sqlx::query("INSERT INTO soorin_workspace_kbs(soc_workspace,kb_id) VALUES($1,$2)")
            .bind(soc)
            .bind(existing.kb_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO soorin_source_authorities(source_id,kb_id,source_system,source_instance,connector_id) VALUES($1,$2,$3,$4,$5)")
            .bind(existing.source_id).bind(existing.kb_id).bind(&existing.source_system).bind(&existing.source_instance).bind(existing.connector_id).execute(&mut *tx).await?;
        existing.kb_id
    } else {
        // Never adopt a legacy KB silently. Its identity must be reconciled separately.
        let legacy: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM soorin_kb_tenants WHERE tenant_id=$1)")
                .bind(soc.to_string())
                .fetch_one(&mut *tx)
                .await?;
        if legacy {
            return Err(AppError::CodedConflict {
                code: "legacy_ownership_conflict",
                message: "legacy ownership requires reconciliation".into(),
            }
            .into());
        }
        let kb = Uuid::now_v7();
        sqlx::query("INSERT INTO knowledge_bases(id,workspace_id,name,kind,visibility,auto_extend_ontology) VALUES($1,$2,$3,'knowledge','restricted',false)")
            .bind(kb).bind(workspace).bind(name).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO kb_members(kb_id,user_id,role,added_by) VALUES($1,$2,'admin',$2)")
            .bind(kb)
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO soorin_kb_tenants(kb_id,tenant_id,source_system,source_instance) VALUES($1,$2,'soc',$2)")
            .bind(kb).bind(soc.to_string()).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO soorin_workspace_kbs(soc_workspace,kb_id) VALUES($1,$2)")
            .bind(soc)
            .bind(kb)
            .execute(&mut *tx)
            .await?;
        install_ontology(&mut tx, kb).await?;
        kb
    };
    if req.active != Some(false) {
        if let Some(e) = &req.existing {
            let exact:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM soorin_source_authorities a JOIN soorin_kb_tenants t USING(kb_id) WHERE a.kb_id=$1 AND a.source_id=$2 AND a.connector_id IS NOT DISTINCT FROM $3 AND t.tenant_id=$4 AND t.source_system=$5 AND t.source_instance=$6 AND a.source_system=$5 AND a.source_instance=$6)")
                .bind(kb).bind(e.source_id).bind(e.connector_id).bind(&e.tenant_id).bind(&e.source_system).bind(&e.source_instance).fetch_one(&mut *tx).await?;
            if !exact {
                return Err(AppError::CodedConflict {
                    code: "legacy_authority_conflict",
                    message: "legacy authority mismatch".into(),
                }
                .into());
            }
        }
        let restricted:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM knowledge_bases WHERE id=$1 AND visibility='restricted' AND kind='knowledge')")
            .bind(kb).fetch_one(&mut *tx).await?;
        if !restricted {
            return Err(AppError::CodedConflict {
                code: "kb_visibility_conflict",
                message: "KB visibility or kind requires review".into(),
            }.into());
        }
        let legacy = req.existing.is_some();
        if legacy && !historical_ontology_base_ready(&mut tx, kb).await? {
            return Err(ontology_conflict());
        }
        if legacy {
            ensure_destination_extension(&mut tx, kb).await?;
        }
        if !ontology_ready(&mut tx, kb, legacy).await? {
            return Err(ontology_conflict());
        }
        sqlx::query("UPDATE knowledge_bases SET name=$2,updated_at=now() WHERE id=$1 AND name<>$2")
            .bind(kb)
            .bind(name)
            .execute(&mut *tx)
            .await?;
    }
    let tenant: String =
        sqlx::query_scalar("SELECT tenant_id FROM soorin_kb_tenants WHERE kb_id=$1")
            .bind(kb)
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;
    Ok(Json(
        json!({"workspace_id":soc,"kb_id":kb,"tenant_id":tenant}),
    ))
}

async fn install_ontology(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    kb: Uuid,
) -> ApiResult<()> {
    let ontology = crate::soc_alignment::vocabulary();
    let mut types = std::collections::HashMap::new();
    for row in ontology["entity_types"].as_array().expect("reviewed types") {
        let id = Uuid::now_v7();
        let key = row["key"].as_str().expect("reviewed key");
        sqlx::query("INSERT INTO entity_types(id,kb_id,key,label) VALUES($1,$2,$3,$4)")
            .bind(id)
            .bind(kb)
            .bind(key)
            .bind(row["label"].as_str())
            .execute(&mut **tx)
            .await?;
        types.insert(key.to_string(), id);
    }
    for row in ontology["relation_types"]
        .as_array()
        .expect("reviewed relations")
    {
        if insert_relation_type(tx, kb, row, &types, false)
            .await?
            .is_none()
        {
            return Err(ontology_conflict());
        }
    }
    Ok(())
}

async fn insert_relation_type(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    kb: Uuid,
    row: &Value,
    types: &std::collections::HashMap<String, Uuid>,
    ignore_existing: bool,
) -> ApiResult<Option<Uuid>> {
    let id = Uuid::now_v7();
    let key = row["key"].as_str().expect("reviewed key");
    let sql = if ignore_existing {
        "INSERT INTO relation_types(id,kb_id,key,label,temporal) VALUES($1,$2,$3,$4,$5)
         ON CONFLICT (kb_id,key) DO NOTHING RETURNING id"
    } else {
        "INSERT INTO relation_types(id,kb_id,key,label,temporal) VALUES($1,$2,$3,$4,$5)
         RETURNING id"
    };
    let inserted: Option<Uuid> = sqlx::query_scalar(sql)
        .bind(id)
        .bind(kb)
        .bind(key)
        .bind(row["label"].as_str().expect("reviewed label"))
        .bind(row["temporal"].as_str().expect("reviewed temporal"))
        .fetch_optional(&mut **tx)
        .await?;
    let Some(id) = inserted else {
        return Ok(None);
    };
    for (field, sql) in [
        (
            "domains",
            "INSERT INTO relation_type_domains(relation_type_id,entity_type_id) VALUES($1,$2)",
        ),
        (
            "ranges",
            "INSERT INTO relation_type_ranges(relation_type_id,entity_type_id) VALUES($1,$2)",
        ),
    ] {
        for key in row[field].as_array().expect("reviewed signatures") {
            sqlx::query(sql)
                .bind(id)
                .bind(
                    types
                        .get(key.as_str().expect("reviewed type"))
                        .expect("reviewed entity type"),
                )
                .execute(&mut **tx)
                .await?;
        }
    }
    Ok(Some(id))
}

fn ontology_conflict() -> ApiErr {
    AppError::CodedConflict {
        code: "kb_ontology_conflict",
        message: "KB ontology requires review".into(),
    }
    .into()
}

fn reviewed_vocabulary(legacy: bool, include_destination: bool) -> Value {
    let mut vocabulary = crate::soc_alignment::vocabulary().clone();
    let relations = vocabulary["relation_types"]
        .as_array_mut()
        .expect("reviewed relations");
    if !include_destination {
        relations.retain(|relation| relation["key"] != "destination_address");
    }
    if legacy {
        for relation in relations {
            if relation["key"] == "destination_address" {
                continue;
            }
            let label = relation["label"].as_str().expect("reviewed label");
            relation["legacy_label"] = json!(utopia_store::ontology::lower_camel(label));
        }
    }
    vocabulary
}

async fn ontology_matches(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    kb: Uuid,
    vocabulary: &Value,
) -> ApiResult<bool> {
    let ready: bool = sqlx::query_scalar(
        r#"
      SELECT NOT EXISTS (
        SELECT FROM jsonb_array_elements($2::jsonb->'entity_types') e
        WHERE NOT EXISTS (SELECT FROM entity_types t WHERE t.kb_id=$1
            AND t.key=e->>'key' AND t.label=e->>'label')
      ) AND NOT EXISTS (
        SELECT FROM jsonb_array_elements($2::jsonb->'relation_types') r
        WHERE NOT EXISTS (SELECT FROM relation_types t WHERE t.kb_id=$1
          AND t.key=r->>'key' AND (t.label=r->>'label' OR t.label=r->>'legacy_label')
          AND t.temporal=r->>'temporal'
          AND (SELECT array_agg(e.key::text ORDER BY e.key) FROM relation_type_domains d
               JOIN entity_types e ON e.id=d.entity_type_id AND e.kb_id=$1 WHERE d.relation_type_id=t.id)
              IS NOT DISTINCT FROM (SELECT array_agg(k ORDER BY k) FROM jsonb_array_elements_text(r->'domains') k)
          AND (SELECT array_agg(e.key::text ORDER BY e.key) FROM relation_type_ranges d
               JOIN entity_types e ON e.id=d.entity_type_id AND e.kb_id=$1 WHERE d.relation_type_id=t.id)
              IS NOT DISTINCT FROM (SELECT array_agg(k ORDER BY k) FROM jsonb_array_elements_text(r->'ranges') k))
      )"#,
    )
    .bind(kb)
    .bind(vocabulary)
    .fetch_one(&mut **tx)
    .await?;
    Ok(ready)
}

async fn historical_ontology_base_ready(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    kb: Uuid,
) -> ApiResult<bool> {
    ontology_matches(tx, kb, &reviewed_vocabulary(true, false)).await
}

/// Add only the reviewed destination signature to an exact legacy workspace.
async fn ensure_destination_extension(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    kb: Uuid,
) -> ApiResult<()> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM relation_types WHERE kb_id=$1 AND key='destination_address')",
    )
    .bind(kb)
    .fetch_one(&mut **tx)
    .await?;
    if exists {
        return Ok(());
    }
    let vocabulary = crate::soc_alignment::vocabulary();
    let row = vocabulary["relation_types"]
        .as_array()
        .expect("reviewed relations")
        .iter()
        .find(|relation| relation["key"] == "destination_address")
        .expect("reviewed destination");
    let types: std::collections::HashMap<String, Uuid> =
        sqlx::query_as("SELECT key,id FROM entity_types WHERE kb_id=$1")
            .bind(kb)
            .fetch_all(&mut **tx)
            .await?
            .into_iter()
            .collect();
    let _ = insert_relation_type(tx, kb, row, &types, true).await?;
    Ok(())
}

/// Only managed KBs may acquire new SOC connector authorities.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceRequest {
    active: bool,
}

pub async fn source(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Path((kb, soc, connector)): Path<(Uuid, Uuid, Uuid)>,
    Json(req): Json<SourceRequest>,
) -> ApiResult<Json<Value>> {
    if !authorized(user.id) {
        return Err(AppError::Forbidden.into());
    }
    utopia_store::access::require_kb(&state.pool, &user, kb, Role::Admin).await?;
    if !utopia_core::secrets::is_ready() {
        return Err(AppError::Forbidden.into());
    }
    let mut tx = state.pool.begin().await?;
    let owner:Option<Uuid>=sqlx::query_scalar("SELECT soc_workspace FROM soorin_workspace_kbs WHERE kb_id=$1 AND (active OR NOT $2) FOR UPDATE")
        .bind(kb).bind(req.active).fetch_optional(&mut *tx).await?;
    if owner != Some(soc) {
        return Err(AppError::NotFound.into());
    }
    let found: Option<Uuid> = sqlx::query_scalar(
        "SELECT source_id FROM soorin_source_authorities WHERE kb_id=$1 AND connector_id=$2",
    )
    .bind(kb)
    .bind(connector)
    .fetch_optional(&mut *tx)
    .await?;
    let id = if let Some(id) = found {
        sqlx::query("UPDATE soorin_source_authorities SET active=$2 WHERE source_id=$1")
            .bind(id)
            .bind(req.active)
            .execute(&mut *tx)
            .await?;
        id
    } else {
        if !req.active {
            return Err(AppError::NotFound.into());
        }
        let id = Uuid::now_v7();
        let token = super::sources_routes::new_ingest_token();
        sqlx::query(
            "INSERT INTO sources(id,kb_id,kind,name,ingest_token) VALUES($1,$2,'statements',$3,$4)",
        )
        .bind(id)
        .bind(kb)
        .bind(connector.to_string())
        .bind(utopia_core::secrets::seal(&token))
        .execute(&mut *tx)
        .await?;
        sqlx::query("INSERT INTO soorin_source_authorities(source_id,kb_id,source_system,source_instance,connector_id) VALUES($1,$2,'splunk',$3,$4)")
            .bind(id).bind(kb).bind(connector.to_string()).bind(connector).execute(&mut *tx).await?;
        id
    };
    let instance: String = sqlx::query_scalar(
        "SELECT source_instance FROM soorin_source_authorities WHERE source_id=$1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    let source = utopia_store::sources::get(&state.pool, id).await?;
    let tenant: String =
        sqlx::query_scalar("SELECT tenant_id FROM soorin_kb_tenants WHERE kb_id=$1")
            .bind(kb)
            .fetch_one(&state.pool)
            .await?;
    Ok(Json(
        json!({"kb_id":kb,"source_id":id,"tenant_id":tenant,"source_system":"splunk","source_instance":instance,"active":req.active,"ingest_token":if req.active {source.ingest_token} else {None}}),
    ))
}

/// Match reviewed signatures without changing any additional historical types.
async fn ontology_ready(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    kb: Uuid,
    legacy: bool,
) -> ApiResult<bool> {
    ontology_matches(tx, kb, &reviewed_vocabulary(legacy, true)).await
}

pub(super) async fn unmanaged(state: &AppState, kb: Uuid) -> ApiResult<()> {
    let managed: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT FROM soorin_workspace_kbs WHERE kb_id=$1)")
            .bind(kb)
            .fetch_one(&state.pool)
            .await?;
    if managed {
        return Err(AppError::Forbidden.into());
    }
    Ok(())
}

/// Authenticate the actual PAT, including legacy tokens issued by a different principal.
pub async fn credential(
    State(state): State<AppState>,
    reader: super::documents_routes::DocumentReader,
    Path(kb): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let pat = reader.pat.ok_or(AppError::Forbidden)?;
    if pat.kb_ids.as_deref() != Some(&[kb][..])
        || !matches!(pat.scope.as_str(), "read" | "receipt_status")
    {
        return Err(AppError::Forbidden.into());
    }
    utopia_store::access::require_kb(&state.pool, &reader.user, kb, Role::Viewer).await?;
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM soorin_workspace_kbs WHERE kb_id=$1 AND active)",
    )
    .bind(kb)
    .fetch_one(&state.pool)
    .await?;
    if !active {
        return Err(AppError::NotFound.into());
    }
    Ok(Json(json!({"kb_id":kb,"scope":pat.scope})))
}
