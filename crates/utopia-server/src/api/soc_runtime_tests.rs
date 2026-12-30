//! Real DB/API tests: never run against a user knowledge base.
use super::*;
use axum::{
    body::{to_bytes, Body},
    http::Request,
};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

fn fixture() -> Value {
    serde_json::from_str::<Value>(include_str!(
        "../../../../soorin/tests/fixtures/soc_canonical_minimal_v1.json"
    ))
    .unwrap()["event"]
        .clone()
}

#[test]
fn python_checksum_is_verified_before_any_registration() {
    let mut event = fixture();
    soc_ingestion::validate(&event).unwrap();
    event["tenant_id"] = json!("other-tenant");
    assert!(soc_ingestion::validate(&event).is_err());
}

#[test]
fn canonical_python_vectors_and_nested_contract_validation() {
    let vectors: Value = serde_json::from_str(include_str!(
        "../../../../soorin/tests/fixtures/soc_checksum_vectors_v3.json"
    ))
    .unwrap();
    for row in vectors["cases"].as_array().unwrap() {
        soc_ingestion::validate(&row["event"]).unwrap_or_else(|e| panic!("{}: {e}", row["name"]));
    }
    for (key, limit) in [("entities", 128), ("relations", 512)] {
        let mut event = fixture();
        event[key] = json!(vec![event[key][0].clone(); limit + 1]);
        assert!(super::soc_event_validation::validate(&event).is_err());
    }
    for (key, bad) in [
        ("relations", json!({})),
        ("facts", json!(false)),
        ("evidence", json!("bad")),
        ("source_references", json!({})),
        ("attributes", json!([])),
    ] {
        let mut event = fixture();
        event[key] = bad;
        assert!(
            super::soc_event_validation::validate(&event).is_err(),
            "{key}"
        );
    }
    for (key, bad) in [
        ("source_identifiers", json!({"alert_id":false})),
        ("aliases", json!("bad")),
        ("provisional", json!("false")),
        ("entity_type", json!("Unknown")),
    ] {
        let mut event = fixture();
        event["entities"][0][key] = bad;
        assert!(
            super::soc_event_validation::validate(&event).is_err(),
            "{key}"
        );
    }
    let mut event = fixture();
    event["facts"] = json!([{"fact_id":"f","subject_entity_id":"soorin:securityalert:test","predicate":"has status","object_value":"open","recorded_at":"2026-11-05T00:00:00Z","evidence_ids":["missing"],"confidence_category":"observed"}]);
    assert!(super::soc_event_validation::validate(&event).is_err());
    event["facts"][0]["evidence_ids"] = json!([]);
    assert!(super::soc_event_validation::validate(&event).is_ok());
    event["facts"][0]["confidence_category"] = json!("model_proposed");
    assert!(super::soc_event_validation::validate(&event).is_err());
    event["facts"][0]["confidence_category"] = json!("observed");
    event["facts"][0]["valid_from"] = json!("2026-11-06T00:00:00Z");
    event["facts"][0]["valid_to"] = json!("2026-11-05T00:00:00Z");
    assert!(super::soc_event_validation::validate(&event).is_err());
}

async fn install_soc_ontology(pool: &sqlx::PgPool, kb: Uuid) -> anyhow::Result<()> {
    let ontology = crate::soc_alignment::vocabulary();
    let mut types = std::collections::HashMap::new();
    for row in ontology["entity_types"].as_array().unwrap() {
        let id = Uuid::now_v7();
        let key = row["key"].as_str().unwrap();
        sqlx::query("INSERT INTO entity_types(id,kb_id,key,label) VALUES($1,$2,$3,$4)")
            .bind(id)
            .bind(kb)
            .bind(key)
            .bind(row["label"].as_str())
            .execute(pool)
            .await?;
        types.insert(key.to_string(), id);
    }
    for row in ontology["relation_types"].as_array().unwrap() {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO relation_types(id,kb_id,key,label,temporal) VALUES($1,$2,$3,$4,$5)",
        )
        .bind(id)
        .bind(kb)
        .bind(row["key"].as_str())
        .bind(row["label"].as_str())
        .bind(row["temporal"].as_str())
        .execute(pool)
        .await?;
        for key in row["domains"].as_array().unwrap() {
            sqlx::query(
                "INSERT INTO relation_type_domains(relation_type_id,entity_type_id) VALUES($1,$2)",
            )
            .bind(id)
            .bind(types[key.as_str().unwrap()])
            .execute(pool)
            .await?;
        }
        for key in row["ranges"].as_array().unwrap() {
            sqlx::query(
                "INSERT INTO relation_type_ranges(relation_type_id,entity_type_id) VALUES($1,$2)",
            )
            .bind(id)
            .bind(types[key.as_str().unwrap()])
            .execute(pool)
            .await?;
        }
    }
    Ok(())
}

async fn receipt_diagnostic(
    app: Router,
    kb: Uuid,
    id: Uuid,
    token: &str,
) -> anyhow::Result<(u16, Value)> {
    let response = app
        .oneshot(
            Request::get(format!("/api/v1/kbs/{kb}/knowledge/receipts/{id}"))
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())?,
        )
        .await?;
    let status = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
    Ok((status, serde_json::from_slice(&bytes)?))
}

async fn call(app: Router, path: String, token: &str, body: Value) -> anyhow::Result<(u16, Value)> {
    let response = app
        .oneshot(
            Request::post(path)
                .header("content-type", "application/json")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::from(body.to_string()))?,
        )
        .await?;
    let status = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
    Ok((status, serde_json::from_slice(&bytes)?))
}

struct RuntimeFixture {
    org: Uuid,
    ws: Uuid,
    kb: Uuid,
    other_kb: Uuid,
    user: Uuid,
    source: Uuid,
    state: AppState,
    cfg: utopia_core::config::AppConfig,
    dir: tempfile::TempDir,
}

async fn setup_runtime(pool: &sqlx::PgPool) -> anyhow::Result<RuntimeFixture> {
    setup_scoped_runtime(pool, [Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7()]).await
}

async fn setup_scoped_runtime(
    pool: &sqlx::PgPool,
    [ws, kb, source]: [Uuid; 3],
) -> anyhow::Result<RuntimeFixture> {
    let (org, other_kb, user) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    sqlx::raw_sql(&format!("INSERT INTO organizations(id,name) VALUES('{org}','soc-runtime-test');
      INSERT INTO workspaces(id,org_id,name) VALUES('{ws}','{org}','soc-runtime-test');
      INSERT INTO users(id,org_id,email,display_name,password_hash) VALUES('{user}','{org}','{user}@synthetic.example','test','unused');
      INSERT INTO knowledge_bases(id,workspace_id,name) VALUES('{kb}','{ws}','soc-a'),('{other_kb}','{ws}','soc-b');
      INSERT INTO kb_members(kb_id,user_id,role) VALUES('{kb}','{user}','admin');
      INSERT INTO sources(id,kb_id,kind,name,ingest_token) VALUES('{source}','{kb}','statements','synthetic','synthetic-only-token');
      INSERT INTO soorin_kb_tenants(kb_id,tenant_id,source_system,source_instance) VALUES('{kb}','tenant-blue','splunk','splunk-e2e');"))
      .execute(pool).await?;
    install_soc_ontology(pool, kb).await?;
    let dir = tempfile::tempdir()?;
    let cfg = utopia_core::config::AppConfig {
        data_dir: dir.path().to_string_lossy().into_owned(),
        ..Default::default()
    };
    let search = std::sync::Arc::new(utopia_search::SearchIndex::open(
        &dir.path().join("search"),
    )?);
    let state = AppState::new(pool.clone(), &cfg, search, "test-only".into());
    Ok(RuntimeFixture {
        org,
        ws,
        kb,
        other_kb,
        user,
        source,
        state,
        cfg,
        dir,
    })
}

#[path = "soc_pipeline_tests.rs"]
mod pipeline_qa;
#[path = "soc_queue_tests.rs"]
mod queue;

#[tokio::test]
async fn receipt_replay_materialization_binding_and_tenant_isolation() -> anyhow::Result<()> {
    let Some(url) = utopia_store::test_db::url() else {
        return Ok(());
    };
    let pool = sqlx::PgPool::connect(&url).await?;
    let RuntimeFixture {
        org,
        ws,
        kb,
        other_kb,
        user,
        source,
        state,
        cfg,
        dir: _dir,
    } = setup_runtime(&pool).await?;
    let app = router(state.clone(), &cfg);
    let session = crate::auth::issue_token(&state, user)?;
    // Source boundaries protect established provisional v1 keys, which omit
    // source namespace when no authority exists. Rebinding may not mix scopes.
    let response = app.clone().oneshot(Request::put(format!("/api/v1/kbs/{kb}/knowledge/binding"))
        .header("content-type", "application/json").header("authorization", format!("Bearer {session}"))
        .body(Body::from(json!({"tenant_id":"tenant-blue","source_system":"edr","source_instance":"another-source"}).to_string()))?).await?;
    assert_eq!(response.status().as_u16(), 409);
    let curated = json!({"profile":"agentic-soc.splunk-curated.v1", "record":{
        "alert_row_id":"synthetic-preview", "event_time":"2026-11-01T10:00:00Z", "host":"host.example"}});
    let preview_path = format!("/api/v1/sources/{source}/soc/preview");
    assert_eq!(
        call(app.clone(), preview_path.clone(), "wrong", curated.clone())
            .await?
            .0,
        401
    );
    let (preview_status, preview) =
        call(app.clone(), preview_path, "synthetic-only-token", curated).await?;
    assert_eq!(preview_status, 200);
    assert_eq!(preview["supports_acceptance_run"], true);
    assert_eq!(preview["persistent_writes"], false);
    assert_eq!(preview["knowledge_base_id"], json!(kb));
    assert_eq!(preview["source_id"], json!(source));
    assert_eq!(
        preview["canonical_event"]["source_record_id"],
        "synthetic-preview"
    );
    assert_eq!(preview["canonical_event"]["tenant_id"], "tenant-blue");
    let receipt_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM soorin_ingestion_receipts WHERE source_id=$1")
            .bind(source)
            .fetch_one(&pool)
            .await?;
    assert_eq!(receipt_count, 0);
    let event = fixture();
    let path = format!("/api/v1/sources/{source}/knowledge-events");
    assert_eq!(
        call(app.clone(), path.clone(), "wrong", event.clone())
            .await?
            .0,
        401
    );
    let (status, receipt) = call(
        app.clone(),
        path.clone(),
        "synthetic-only-token",
        event.clone(),
    )
    .await?;
    assert_eq!(status, 200, "{receipt}");
    let received: Uuid = receipt["receipt_id"].as_str().unwrap().parse()?;
    let receipt_timestamp = || {
        sqlx::query_scalar::<_, chrono::DateTime<chrono::Utc>>(
            "SELECT updated_at FROM soorin_ingestion_receipts WHERE id=$1",
        )
        .bind(received)
        .fetch_one(&pool)
    };
    let original_update = receipt_timestamp().await?;
    let (status, replay) = call(app.clone(), path, "synthetic-only-token", event).await?;
    assert_eq!(status, 200);
    assert_eq!(receipt["receipt_id"], replay["receipt_id"]);
    assert_eq!(receipt["job_id"], replay["job_id"]);
    assert_eq!(receipt["replayed"], false);
    assert_eq!(replay["replayed"], true);
    let collision = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sources/{source}/knowledge-events"))
                .header("content-type", "application/json")
                .header("authorization", "Bearer synthetic-only-token")
                .header("x-soorin-acceptance-run", Uuid::now_v7().to_string())
                .body(Body::from(fixture().to_string()))?,
        )
        .await?;
    assert_eq!(collision.status().as_u16(), 409);
    let calls = (0..8).map(|_| {
        call(
            app.clone(),
            format!("/api/v1/sources/{source}/knowledge-events"),
            "synthetic-only-token",
            fixture(),
        )
    });
    for result in futures_util::future::join_all(calls).await {
        let (status, value) = result?;
        assert_eq!(status, 200);
        assert_eq!(value["job_id"], receipt["job_id"]);
    }
    assert_eq!(receipt_timestamp().await?, original_update);
    let id = receipt["receipt_id"].as_str().unwrap().parse()?;
    // No asynchronous graph yet: durable receipt remains submitted for retry.
    // A competing owner is preserved, and contention does not consume retries.
    let lease_owner = Uuid::now_v7();
    sqlx::query("INSERT INTO soorin_ingestion_leases(source_id,owner,expires_at) VALUES($1,$2,now()+interval '2 minutes')")
        .bind(source).bind(lease_owner).execute(&pool).await?;
    let busy = soc_ingestion::process(&state, id).await.unwrap_err();
    assert!(utopia_core::is_deferred(&busy).is_some());
    let owner: Uuid =
        sqlx::query_scalar("SELECT owner FROM soorin_ingestion_leases WHERE source_id=$1")
            .bind(source)
            .fetch_one(&pool)
            .await?;
    assert_eq!(owner, lease_owner);
    // Crash/cancellation recovery takes over an expired lease.
    sqlx::query("UPDATE soorin_ingestion_leases SET expires_at=now()-interval '1 second' WHERE source_id=$1")
        .bind(source).execute(&pool).await?;
    let pending = soc_ingestion::process(&state, id).await.unwrap_err();
    assert!(utopia_core::is_deferred(&pending).is_some());
    // The dependency marker exists while this receipt awaits its document.
    // Wakeups are scoped hints and cannot advance the receipt itself.
    let parent: i64 = sqlx::query_scalar(
        "UPDATE jobs SET failure_class='deferred',run_at=now()+interval '15 seconds'
        WHERE id=(SELECT job_id FROM soorin_ingestion_receipts WHERE id=$1) RETURNING id",
    )
    .bind(id)
    .fetch_one(&pool)
    .await?;
    soc_ingestion::wake_projected(&pool, other_kb).await?;
    assert!(
        !sqlx::query_scalar::<_, bool>("SELECT run_at<=now() FROM jobs WHERE id=$1")
            .bind(parent)
            .fetch_one(&pool)
            .await?
    );
    soc_ingestion::wake_projected(&pool, kb).await?;
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT run_at<=now() FROM jobs WHERE id=$1")
            .bind(parent)
            .fetch_one(&pool)
            .await?
    );
    let leased: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM soorin_ingestion_leases WHERE source_id=$1)",
    )
    .bind(source)
    .fetch_one(&pool)
    .await?;
    assert!(!leased);
    let doc: Uuid = sqlx::query_scalar("SELECT id FROM documents WHERE source_id=$1")
        .bind(source)
        .fetch_one(&pool)
        .await?;
    // A historical exhausted child has no persisted classification. Its
    // parent must expose repair and retain the submitted source revision.
    sqlx::query("UPDATE jobs SET status='failed' WHERE kind='process_document' AND payload->>'document_id'=$1")
        .bind(doc.to_string()).execute(&pool).await?;
    utopia_store::documents::set_failed(&pool, doc, "synthetic provider outage").await?;
    sqlx::query("UPDATE jobs SET failure_class='terminal',document_version=(SELECT max(version) FROM document_versions WHERE document_id::text=$1) WHERE kind='process_document' AND payload->>'document_id'=$1")
        .bind(doc.to_string()).execute(&pool).await?;
    let terminal = soc_ingestion::process(&state, id).await.unwrap_err();
    assert!(utopia_core::is_terminal(&terminal));
    sqlx::query("UPDATE jobs SET document_version=0 WHERE kind='process_document' AND payload->>'document_id'=$1").bind(doc.to_string()).execute(&pool).await?;
    assert!(
        utopia_core::is_deferred(&soc_ingestion::process(&state, id).await.unwrap_err()).is_some()
    );
    sqlx::query("UPDATE jobs SET failure_class=NULL WHERE kind='process_document' AND payload->>'document_id'=$1")
        .bind(doc.to_string()).execute(&pool).await?;
    let dependency = soc_ingestion::process(&state, id).await.unwrap_err();
    assert!(
        utopia_core::is_deferred(&dependency).is_some(),
        "{dependency:#}"
    );
    let calls = (0..5).map(|_| {
        call(
            app.clone(),
            format!("/api/v1/kbs/{kb}/knowledge/receipts/{id}/retry"),
            &session,
            json!({}),
        )
    });
    for result in futures_util::future::join_all(calls).await {
        assert_eq!(result?.0, 200);
    }
    let repairs: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE kind='process_document' AND payload->>'document_id'=$1 AND status='queued'")
        .bind(doc.to_string()).fetch_one(&pool).await?;
    assert_eq!(repairs, 1);
    let provider = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .respond_with(wiremock::ResponseTemplate::new(429).insert_header("Retry-After", "2"))
        .mount(&provider)
        .await;
    sqlx::query("INSERT INTO llm_settings(workspace_id,embed_base_url,embed_model,embed_dim) VALUES($1,$2,'synthetic',2)")
        .bind(ws).bind(provider.uri()).execute(&pool).await?;
    // A repaired document should release its particular deferred parent.
    let parent: i64 = sqlx::query_scalar(
        "UPDATE jobs SET failure_class='deferred',run_at=now()+interval '15 seconds'
         WHERE id=(SELECT job_id FROM soorin_ingestion_receipts WHERE id=$1) RETURNING id",
    )
    .bind(id)
    .fetch_one(&pool)
    .await?;
    crate::pipeline::process_document(&state, doc).await?;
    crate::extraction::extract_document(&state, doc, Default::default()).await?;
    let ready: bool = sqlx::query_scalar(
        "SELECT run_at<=now() AND status='queued' AND failure_class='deferred' FROM jobs WHERE id=$1",
    )
    .bind(parent)
    .fetch_one(&pool)
    .await?;
    assert!(ready);
    // A completion arriving before the defer acknowledgement is consumed
    // exactly once. A different receipt cannot advance this job.
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE jobs SET status='running' WHERE id=$1")
        .bind(parent)
        .execute(&mut *tx)
        .await?;
    for (receipt, expected) in [(Uuid::now_v7(), false), (id, true)] {
        sqlx::query("SELECT soorin_wake_receipt($1,$2)")
            .bind(receipt)
            .bind(parent)
            .execute(&mut *tx)
            .await?;
        let marked: bool =
            sqlx::query_scalar("SELECT soc_dependency_changed FROM jobs WHERE id=$1")
                .bind(parent)
                .fetch_one(&mut *tx)
                .await?;
        assert_eq!(marked, expected);
    }
    let released: bool = sqlx::query_scalar(
        "UPDATE jobs SET status='queued', failure_class='deferred', run_at=now()+interval '15 seconds'
         WHERE id=$1 RETURNING run_at<=clock_timestamp() AND NOT soc_dependency_changed",
    )
    .bind(parent)
    .fetch_one(&mut *tx)
    .await?;
    assert!(released);
    tx.rollback().await?;
    crate::soc_alignment::types(&pool, kb).await?;
    crate::soc_alignment::phrases(&pool, kb).await?;
    utopia_store::materialize::materialize(&pool, kb).await?;
    soc_ingestion::process(&state, id).await?;
    let enrichment: utopia_store::jobs::Job = sqlx::query_as(
        "SELECT id,kind,payload,attempts,max_attempts,now() AS locked_at FROM jobs WHERE kind='soc_reembed_document' AND payload->>'document_id'=$1",
    ).bind(doc.to_string()).fetch_one(&pool).await?;
    let unavailable = crate::dispatch(&state, &enrichment).await.unwrap_err();
    let rate_limit = utopia_llm::rate_limited(&unavailable).unwrap_or_else(|| {
        panic!("synthetic embedding provider did not classify 429: {unavailable:#}")
    });
    assert_eq!(
        rate_limit.retry_after,
        Some(std::time::Duration::from_secs(2))
    );
    let failed_charge: i64 =
        sqlx::query_scalar("SELECT charged_ms FROM soorin_soc_embedding_work WHERE document_id=$1")
            .bind(doc)
            .fetch_one(&pool)
            .await?;
    assert_eq!(
        failed_charge, 12000,
        "failed dispatch refunded an unverified provider result"
    );
    let search_path = format!("/api/v1/kbs/{kb}/search");
    let (code, fallback) = call(
        app.clone(),
        search_path.clone(),
        &session,
        json!({"q":"A1"}),
    )
    .await?;
    assert_eq!(code, 200);
    assert_eq!(fallback["retrieval"]["dense_executed"], false);
    assert_eq!(fallback["retrieval"]["lexical_method"], "tantivy_bm25");
    crate::errata::schedule_if_ready(&state, kb).await?;
    let errata_jobs: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM jobs WHERE kind='errata_review' AND payload->>'kb_id'=$1",
    )
    .bind(kb.to_string())
    .fetch_one(&pool)
    .await?;
    assert_eq!(errata_jobs, 0);
    crate::errata::review(&state, kb).await?;
    provider.reset().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .respond_with(
            wiremock::ResponseTemplate::new(200)
                .set_body_json(json!({"data":[{"index":0,"embedding":[1.0,0.0]}]})),
        )
        .mount(&provider)
        .await;
    crate::dispatch(&state, &enrichment).await?;
    let embedded: i64 = sqlx::query_scalar("SELECT count(*) FROM chunks WHERE document_id=$1 AND superseded_at IS NULL AND embedding IS NOT NULL")
        .bind(doc).fetch_one(&pool).await?;
    assert_eq!(embedded, 1);
    sqlx::query("INSERT INTO memberships(workspace_id,user_id,role) VALUES($1,$2,'admin')")
        .bind(ws)
        .bind(user)
        .execute(&pool)
        .await?;
    let backfill = format!("/api/v1/workspaces/{ws}/settings/embedding/backfill");
    sqlx::query("UPDATE chunks SET embedding='[0,0]'::vector WHERE document_id=$1 AND superseded_at IS NULL")
        .bind(doc)
        .execute(&pool)
        .await?;
    let (first, second) = tokio::join!(
        call(app.clone(), backfill.clone(), &session, json!({})),
        call(app.clone(), backfill.clone(), &session, json!({})),
    );
    for response in [first?, second?] {
        let (code, result) = response;
        assert_eq!(code, 200);
        assert_eq!(result["queued"], 1);
        assert_eq!(result["eligible_documents"], 1);
        assert_eq!(result["new_jobs"], 0);
        assert_eq!(result["already_pending"], 1);
    }
    let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE kind='soc_reembed_document' AND status='queued' AND payload->>'document_id'=$1")
        .bind(doc.to_string()).fetch_one(&pool).await?;
    assert_eq!(queued, 1);
    crate::dispatch(&state, &enrichment).await?;
    let (code, result) = call(app.clone(), backfill, &session, json!({})).await?;
    assert_eq!(code, 200);
    assert_eq!(result["queued"], 0);
    // A previously completed delivery must be rescheduled after a fingerprint
    // change. Concurrent backfills still insert exactly one new queued job.
    sqlx::query("UPDATE jobs SET status='done' WHERE id=$1")
        .bind(enrichment.id)
        .execute(&pool)
        .await?;
    sqlx::query(
        "UPDATE chunks SET embedding_model='stale' WHERE document_id=$1 AND superseded_at IS NULL",
    )
    .bind(doc)
    .execute(&pool)
    .await?;
    let backfill = format!("/api/v1/workspaces/{ws}/settings/embedding/backfill");
    let (first, second) = tokio::join!(
        call(app.clone(), backfill.clone(), &session, json!({})),
        call(app.clone(), backfill.clone(), &session, json!({})),
    );
    let mut inserted = 0;
    for (code, result) in [first?, second?] {
        assert_eq!(code, 200);
        assert_eq!(result["eligible_documents"], 1);
        inserted += result["new_jobs"].as_u64().unwrap();
    }
    assert_eq!(inserted, 1);
    // Two workers racing a stale-model repair consume a single reservation.
    let before = provider.received_requests().await.unwrap().len();
    let (a, b) = tokio::join!(
        crate::dispatch(&state, &enrichment),
        crate::dispatch(&state, &enrichment)
    );
    for r in [a, b] {
        if let Err(e) = r {
            assert!(utopia_core::is_deferred(&e).is_some(), "{e:#}");
        }
    }
    assert_eq!(
        provider.received_requests().await.unwrap().len(),
        before + 1
    );
    let attempts: i32 =
        sqlx::query_scalar("SELECT attempts FROM soorin_soc_embedding_work WHERE document_id=$1")
            .bind(doc)
            .fetch_one(&pool)
            .await?;
    assert_eq!(attempts, 4);
    // Simulate an expired worker after its fourth reservation. A fresh dispatch
    // must not spend that allowance again, even if the previous output is lost.
    sqlx::query("UPDATE chunks SET embedding_model='obsolete' WHERE document_id=$1")
        .bind(doc)
        .execute(&pool)
        .await?;
    sqlx::query("UPDATE soorin_soc_embedding_work SET outcome='running',lease=$2,expires_at=now()-interval '1 minute' WHERE document_id=$1").bind(doc).bind(Uuid::now_v7()).execute(&pool).await?;
    for _ in 0..2 {
        let err = crate::dispatch(&state, &enrichment).await.unwrap_err();
        assert!(utopia_core::is_terminal(&err), "{err:#}");
    }
    let (_, limited) = receipt_diagnostic(app.clone(), kb, id, &session).await?;
    assert_eq!(limited["document"]["embedding_outcome"], "limited");
    assert_eq!(limited["readiness"]["semantic_index_ready"], false);
    assert_eq!(limited["readiness"]["graph_extracted"], true);
    assert_eq!(
        provider.received_requests().await.unwrap().len(),
        before + 1
    );
    // A timeout may leave the provider running. The entire dispatch window
    // remains charged even if a different worker immediately attempts recovery.
    let config = utopia_store::settings::get(&pool, ws).await?.unwrap();
    let client = crate::llm_util::embed_client(&config).unwrap();
    let document = utopia_store::documents::get(&pool, doc).await?;
    let charged: i64 =
        sqlx::query_scalar("SELECT charged_ms FROM soorin_soc_embedding_work WHERE document_id=$1")
            .bind(doc)
            .fetch_one(&pool)
            .await?;
    provider.reset().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .respond_with(
            wiremock::ResponseTemplate::new(200).set_delay(std::time::Duration::from_secs(1)),
        )
        .mount(&provider)
        .await;
    let err = crate::soc_embedding::run_with_limits(
        &state,
        &document,
        &config,
        &client,
        (6, charged + 250),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("soc_embedding_timeout"), "{err:#}");
    let err = crate::soc_embedding::run_with_limits(
        &state,
        &document,
        &config,
        &client,
        (6, charged + 250),
    )
    .await
    .unwrap_err();
    assert!(utopia_core::is_terminal(&err));
    assert_eq!(provider.received_requests().await.unwrap().len(), 1);
    // A replacement can arrive after reservation but before inference
    // completes. The old version must neither publish nor retain a lease.
    provider.reset().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .respond_with(
            wiremock::ResponseTemplate::new(200)
                .set_body_json(json!({"data":[{"index":0,"embedding":[0.,1.]}]}))
                .set_delay(std::time::Duration::from_millis(500)),
        )
        .mount(&provider)
        .await;
    let replace = async {
        tokio::time::timeout(std::time::Duration::from_secs(4), async {
            while provider.received_requests().await.unwrap().is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await?;
        sqlx::query("UPDATE documents SET sha256=repeat('a',64) WHERE id=$1")
            .bind(doc)
            .execute(&pool)
            .await?;
        Ok::<(), anyhow::Error>(())
    };
    let (result, replaced) = tokio::join!(
        crate::soc_embedding::run_with_limits(
            &state,
            &document,
            &config,
            &client,
            (6, charged + 12250)
        ),
        replace
    );
    replaced?;
    assert_eq!(
        result.unwrap_err().to_string(),
        "soc_embedding_version_changed"
    );
    let retired: (String, bool, i64, String) = sqlx::query_as(
        "SELECT w.outcome,w.lease IS NULL AND w.expires_at IS NULL,w.charged_ms,c.embedding_model
         FROM soorin_soc_embedding_work w JOIN chunks c ON c.id=w.chunk_id WHERE w.document_id=$1",
    )
    .bind(doc)
    .fetch_one(&pool)
    .await?;
    assert_eq!(
        retired,
        ("failed".into(), true, charged + 12250, "obsolete".into())
    );
    sqlx::query("UPDATE documents SET sha256=$2 WHERE id=$1")
        .bind(doc)
        .bind(&document.sha256)
        .execute(&pool)
        .await?;
    provider.reset().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .respond_with(
            wiremock::ResponseTemplate::new(200)
                .set_body_json(json!({"data":[{"index":0,"embedding":[1.,0.]}]})),
        )
        .mount(&provider)
        .await;
    // Restore the tested vector's fingerprint for the remaining retrieval tests.
    let settings = utopia_store::settings::get(&pool, ws).await?.unwrap();
    sqlx::query("UPDATE chunks SET embedding_model=$2 WHERE document_id=$1")
        .bind(doc)
        .bind(utopia_store::soorin_embeddings::identity(&settings))
        .execute(&pool)
        .await?;
    sqlx::query("DELETE FROM memberships WHERE workspace_id=$1 AND user_id=$2")
        .bind(ws)
        .bind(user)
        .execute(&pool)
        .await?;
    let (code, recovered) = call(
        app.clone(),
        search_path.clone(),
        &session,
        json!({"q":"A1"}),
    )
    .await?;
    assert_eq!(code, 200);
    assert_eq!(recovered["retrieval"]["dense_executed"], true);
    assert_eq!(recovered["retrieval"]["score_type"], "rank_fusion");
    assert!(recovered["retrieval"]["returned"].as_u64().unwrap() > 0);
    sqlx::query("DELETE FROM llm_settings WHERE workspace_id=$1")
        .bind(ws)
        .execute(&pool)
        .await?;
    let (status,linked):(String,Option<Uuid>)=sqlx::query_as("SELECT r.status,i.utopia_entity_id FROM soorin_ingestion_receipts r JOIN soorin_canonical_identities i ON i.kb_id=r.kb_id WHERE r.id=$1").bind(id).fetch_one(&pool).await?;
    assert_eq!(status, "bound");
    assert!(linked.is_some());
    let entity_id = linked.unwrap();
    let (pat_view, pat) =
        utopia_store::tokens::issue(&pool, user, "SOC read test", "read", Some(&[kb]), None)
            .await?;
    assert_eq!(
        call(app.clone(), search_path.clone(), &pat, json!({"q":"A1"}))
            .await?
            .0,
        200
    );
    assert!(matches!(
        call(
            app.clone(),
            format!("/api/v1/kbs/{other_kb}/search"),
            &pat,
            json!({"q":"A1"})
        )
        .await?
        .0,
        403 | 404
    ));
    let (receipt_view, receipt_pat) = utopia_store::tokens::issue(
        &pool,
        user,
        "SOC receipt test",
        "receipt_status",
        Some(&[kb]),
        None,
    )
    .await?;
    for (scope, token, expected) in [
        (kb, receipt_pat.as_str(), 200),
        (other_kb, receipt_pat.as_str(), 403),
        (kb, pat.as_str(), 403),
        (kb, session.as_str(), 200),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/v1/kbs/{scope}/knowledge/receipts/{id}/status"
                ))
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), expected);
        if expected == 200 {
            let payload: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 4096).await?)?;
            assert_eq!(payload["receipt_id"], json!(id));
            assert_eq!(payload["source_id"], json!(source));
            assert_eq!(payload["status"], "bound");
            assert!(payload.get("document").is_none() && payload.get("payload").is_none());
        }
    }
    for (path, payload) in [
        (search_path.clone(), json!({"q":"fixture"})),
        (
            format!("/api/v1/kbs/{kb}/knowledge/context"),
            json!({"entity":"fixture","tenant_id":"tenant-blue"}),
        ),
        (
            format!("/api/v1/kbs/{kb}/mcp"),
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::post(path)
                    .header("authorization", format!("Bearer {receipt_pat}"))
                    .header("content-type", "application/json")
                    .body(Body::from(payload.to_string()))?,
            )
            .await?;
        assert_eq!(response.status(), 403);
    }
    utopia_store::tokens::revoke(&pool, user, receipt_view.id).await?;
    let response = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/kbs/{kb}/knowledge/receipts/{id}/status"))
                .header("authorization", format!("Bearer {receipt_pat}"))
                .body(Body::empty())?,
        )
        .await?;
    assert_eq!(response.status(), 401);
    utopia_store::tokens::revoke(&pool, user, pat_view.id).await?;
    assert_eq!(
        call(app.clone(), search_path, &pat, json!({"q":"A1"}))
            .await?
            .0,
        401
    );

    let resolve_path = format!("/api/v1/kbs/{kb}/knowledge/resolve");
    let authority = json!({"tenant_id":"tenant-blue","source_system":"splunk","source_instance":"splunk-e2e",
        "entity_type":"SecurityAlert","authority_name":"alert_id","source_identifier":"A1"});
    let (status, resolution) = call(
        app.clone(),
        resolve_path.clone(),
        &session,
        authority.clone(),
    )
    .await?;
    assert_eq!(status, 200, "{resolution}");
    assert_eq!(resolution["status"], "resolved", "{resolution}");
    assert_eq!(resolution["candidates"][0]["entity_id"], json!(entity_id));
    for (field, value, expected) in [
        ("tenant_id", "red", 404),
        ("source_instance", "other", 404),
        ("source_identifier", "unknown", 200),
        ("scope", "different-network", 200),
    ] {
        let mut query = authority.clone();
        query[field] = json!(value);
        let (status, result) = call(app.clone(), resolve_path.clone(), &session, query).await?;
        assert_eq!(status, expected);
        if status == 200 {
            assert_eq!(result["status"], "not_found");
        }
    }
    let (status, _) = call(
        app.clone(),
        format!("/api/v1/kbs/{other_kb}/knowledge/resolve"),
        &session,
        authority,
    )
    .await?;
    assert!(matches!(status, 403 | 404));

    let now: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&pool)
        .await?;
    let context_path = format!("/api/v1/kbs/{kb}/knowledge/context");
    let historical = json!({"tenant_id":"tenant-blue","entity":entity_id,"as_of":now.to_rfc3339()});
    let (status, old_context) = call(
        app.clone(),
        context_path.clone(),
        &session,
        historical.clone(),
    )
    .await?;
    assert_eq!(status, 200, "{old_context}");
    assert!(!old_context["evidence_references"]
        .as_array()
        .unwrap()
        .is_empty());
    // A later evidence attachment cannot be substituted into the old snapshot.
    sqlx::query("UPDATE fact_evidence SET recorded_at=$2 WHERE fact_id IN (SELECT id FROM facts WHERE kb_id=$1)").bind(kb).bind(now+chrono::Duration::days(1)).execute(&pool).await?;
    let (status, old_context) =
        call(app.clone(), context_path.clone(), &session, historical).await?;
    assert_eq!(status, 200);
    assert_eq!(old_context["retrieval_status"], "partial");
    assert!(old_context["evidence_references"]
        .as_array()
        .unwrap()
        .is_empty());
    let (status, old_entity) = call(
        app.clone(),
        context_path,
        &session,
        json!({"tenant_id":"tenant-blue","entity":entity_id,"as_of":"2000-01-01T00:00:00Z"}),
    )
    .await?;
    assert_eq!(status, 200);
    assert!(old_entity["resolved_entities"]
        .as_array()
        .unwrap()
        .is_empty());
    let (_, replay) = call(
        app.clone(),
        format!("/api/v1/sources/{source}/knowledge-events"),
        "synthetic-only-token",
        fixture(),
    )
    .await?;
    assert_eq!(replay["status"], "bound");
    assert_eq!(replay["job_id"], receipt["job_id"]);
    let query = json!({"tenant_id":"tenant-blue","entity":"A1","limit":10});
    let (status, context) = call(
        app.clone(),
        format!("/api/v1/kbs/{kb}/knowledge/context"),
        &session,
        query.clone(),
    )
    .await?;
    assert_eq!(status, 200, "{context}");
    assert_eq!(context["schema_version"], "soorin.knowledge-context.v2");
    let (status, limited) = call(
        app.clone(),
        format!("/api/v1/kbs/{kb}/knowledge/context"),
        &session,
        json!({"tenant_id":"tenant-blue","entity":"A1","limit":1}),
    )
    .await?;
    assert_eq!(status, 200);
    assert_eq!(limited["bounds"]["returned_count"], 1);
    assert_eq!(limited["bounds"]["truncated"], true);
    assert_eq!(limited["retrieval_status"], "partial");
    let (status, _) = call(
        app.clone(),
        format!("/api/v1/kbs/{other_kb}/knowledge/context"),
        &session,
        query,
    )
    .await?;
    assert!(matches!(status, 403 | 404));
    let (status, _) = call(
        app.clone(),
        format!("/api/v1/kbs/{kb}/knowledge/context"),
        &session,
        json!({"tenant_id":"tenant-red","entity":"A1"}),
    )
    .await?;
    assert_eq!(status, 404);
    // Native Search invokes the configured reranker after KB/record filtering.
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = calls.clone();
    let model = axum::Router::new().route(
        "/rerank",
        axum::routing::post(move |Json(body): Json<Value>| {
            let seen = seen.clone();
            async move {
                seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Json(Value::Array(
                    body["texts"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .enumerate()
                        .map(|(i, _)| json!({"index":i,"score":1.0}))
                        .collect(),
                ))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move {
        axum::serve(listener, model).await.unwrap();
    });
    sqlx::query("INSERT INTO soorin_workspace_runtime(workspace_id,reranker) VALUES($1,$2)")
        .bind(ws)
        .bind(json!({"enabled":true,"base_url":base,"model":"synthetic-reranker","fallback":false}))
        .execute(&pool)
        .await?;
    let (status, search) = call(
        router(state.clone(), &cfg),
        format!("/api/v1/kbs/{kb}/search"),
        &session,
        json!({"q":"A1","top_k":5}),
    )
    .await?;
    assert_eq!(status, 200, "{search}");
    assert_eq!(search["retrieval"]["reranker_status"], "complete");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    server.abort();
    let _ = server.await;
    for (fallback, expected) in [(false, 500), (true, 200)] {
        sqlx::query("UPDATE soorin_workspace_runtime SET reranker=jsonb_set(reranker,'{fallback}',$2) WHERE workspace_id=$1")
            .bind(ws).bind(json!(fallback)).execute(&pool).await?;
        let (status, response) = call(
            router(state.clone(), &cfg),
            format!("/api/v1/kbs/{kb}/search"),
            &session,
            json!({"q":"A1"}),
        )
        .await?;
        assert_eq!(status, expected);
        if fallback {
            assert_eq!(response["retrieval"]["reranker_status"], "fallback");
            assert!(!response["results"].as_array().unwrap().is_empty());
        }
    }
    sqlx::query("DELETE FROM jobs WHERE payload->>'kb_id'=$1 OR payload->>'document_id'=$2")
        .bind(kb.to_string())
        .bind(doc.to_string())
        .execute(&pool)
        .await?;
    // A persisted receipt admitted by an older validator must not silently bind
    // after its unknown relation is skipped. Keep it intact for explicit review.
    let invalid_receipt = Uuid::now_v7();
    let mut invalid = fixture();
    invalid["relations"] = json!([{"relation_id":"legacy-unknown","relation_type":"unknown_relation",
        "subject_entity_id":invalid["entities"][0]["entity_id"],"object_entity_id":invalid["entities"][0]["entity_id"],
        "confidence_category":"observed","evidence_ids":[],"attributes":{}}]);
    sqlx::query("INSERT INTO soorin_ingestion_receipts(id,kb_id,source_id,source_key,checksum,payload) VALUES($1,$2,$3,'legacy-invalid','synthetic',$4)")
        .bind(invalid_receipt).bind(kb).bind(source).bind(&invalid).execute(&pool).await?;
    soc_ingestion::process(&state, invalid_receipt).await?;
    let status: (String, Option<String>) =
        sqlx::query_as("SELECT status,failure_code FROM soorin_ingestion_receipts WHERE id=$1")
            .bind(invalid_receipt)
            .fetch_one(&pool)
            .await?;
    assert_eq!(status.0, "quarantined");
    assert_eq!(status.1.as_deref(), Some("stored_event_requires_review"));
    // Migration 10008 retains ordinary receipts and scopes synthetic pages.
    let run_id = Uuid::now_v7();
    let synthetic_id = Uuid::now_v7();
    sqlx::query("INSERT INTO soorin_ingestion_receipts(id,kb_id,source_id,source_key,checksum,payload,acceptance_run)
        VALUES($1,$2,$3,'synthetic-page','synthetic',$4,$5)")
        .bind(synthetic_id).bind(kb).bind(source).bind(&invalid).bind(run_id)
        .execute(&pool).await?;
    let receipt_path = format!("/api/v1/kbs/{kb}/knowledge/receipts");
    for (suffix, expected) in [("".to_owned(), 3), (format!("?acceptance_run={run_id}"), 1)] {
        let response = router(state.clone(), &cfg)
            .oneshot(
                Request::get(format!("{receipt_path}{suffix}"))
                    .header("authorization", format!("Bearer {session}"))
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status().as_u16(), 200);
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
        let result: Value = serde_json::from_slice(&bytes)?;
        let list = result["receipts"].as_array().unwrap();
        assert_eq!(list.len(), expected);
        assert!(list
            .iter()
            .any(|row| row["receipt_id"] == json!(synthetic_id)));
    }
    let app = router(state.clone(), &cfg);
    // The curated ingest route creates the same native receipt and preserves
    // source authentication/checksum idempotency before any graph work.
    let curated = json!({"profile":"agentic-soc.splunk-curated.v1","record":{
        "alert_row_id":"synthetic-http-ingest","event_time":"2026-11-01T10:00:00Z",
        "title":"Password Spray Detection Source Alert","hostname":"http.synthetic.example"}});
    let curated = match std::env::var_os("AISOC_TKG_TEST_FROZEN_ALERT") {
        Some(path) => serde_json::from_slice(&std::fs::read(path)?)?,
        None => curated,
    };
    let alert_row_id = curated["record"]["alert_row_id"].clone();
    let (code, preview) = call(
        app.clone(),
        format!("/api/v1/sources/{source}/soc/preview"),
        "synthetic-only-token",
        curated.clone(),
    )
    .await?;
    assert_eq!(code, 200, "{preview}");
    assert_eq!(preview["canonical_event"]["source_record_id"], alert_row_id);
    let path = format!("/api/v1/sources/{source}/soc/ingest");
    let (code, first) = call(
        app.clone(),
        path.clone(),
        "synthetic-only-token",
        curated.clone(),
    )
    .await?;
    assert_eq!(code, 200, "{first}");
    let (code, duplicate) = call(app.clone(), path, "synthetic-only-token", curated).await?;
    assert_eq!(code, 200, "{duplicate}");
    assert_eq!(first["receipt_id"], duplicate["receipt_id"]);
    assert_eq!(first["job_id"], duplicate["job_id"]);
    let receipt_id: Uuid = first["receipt_id"].as_str().unwrap().parse()?;
    assert!(utopia_core::is_deferred(
        &soc_ingestion::process(&state, receipt_id)
            .await
            .unwrap_err()
    )
    .is_some());
    let (_, detail) = receipt_diagnostic(app.clone(), kb, receipt_id, &session).await?;
    let document: Uuid = detail["document"]["document_id"]
        .as_str()
        .unwrap()
        .parse()?;
    crate::pipeline::process_document(&state, document).await?;
    let (chunk, text): (Uuid, String) =
        sqlx::query_as("SELECT id,text FROM chunks WHERE document_id=$1 AND superseded_at IS NULL")
            .bind(document)
            .fetch_one(&pool)
            .await?;
    assert!(text.contains("Password Spray Detection Source Alert"));
    let hits = state
        .search
        .search(&kb.to_string(), "password spray detection", 100)?;
    assert!(hits.iter().any(|hit| hit.chunk_id == chunk.to_string()));
    assert!(state
        .search
        .search(&other_kb.to_string(), "password spray detection", 100)?
        .is_empty());
    crate::extraction::extract_document(&state, document, Default::default()).await?;
    crate::soc_alignment::types(&pool, kb).await?;
    crate::soc_alignment::phrases(&pool, kb).await?;
    utopia_store::materialize::materialize(&pool, kb).await?;
    soc_ingestion::process(&state, receipt_id).await?;
    let (_, bound) = receipt_diagnostic(app.clone(), kb, receipt_id, &session).await?;
    assert_eq!(bound["status"], "bound");
    let mut proof = preview["canonical_event"].clone();
    assert!(
        soc_ingestion::current_bound_version(&pool, source, receipt_id, &proof)
            .await?
            .is_some()
    );
    proof["content_checksum"] = json!("wrong");
    assert!(
        soc_ingestion::current_bound_version(&pool, source, receipt_id, &proof)
            .await?
            .is_none()
    );
    let (code, identity) = call(
        app.clone(),
        format!("/api/v1/kbs/{kb}/knowledge/resolve"),
        &session,
        json!({"tenant_id":"tenant-blue","source_system":"splunk","source_instance":"splunk-e2e",
               "entity_type":"SecurityAlert","authority_name":"soc_alert_row_id",
               "source_identifier":alert_row_id}),
    )
    .await?;
    assert_eq!(code, 200, "{identity}");
    assert_eq!(identity["status"], "resolved");
    let entity = &identity["candidates"][0]["entity_id"];
    let (code, context) = call(
        app.clone(),
        format!("/api/v1/kbs/{kb}/knowledge/context"),
        &session,
        json!({"tenant_id":"tenant-blue","entity":entity,"limit":5}),
    )
    .await?;
    assert_eq!(code, 200, "{context}");
    assert_eq!(context["resolved_entities"][0]["id"], *entity);
    let facts = context["facts"].as_array().unwrap();
    assert!(
        !facts.is_empty(),
        "materialized SOC alert should have source facts"
    );
    let (_, pat) =
        utopia_store::tokens::issue(&pool, user, "SOC MCP fixture", "read", Some(&[kb]), None)
            .await?;
    let readiness_path = format!("/api/v1/kbs/{kb}/knowledge/readiness");
    let probe = json!({"tenant_id":"tenant-blue","source_system":"splunk","source_instance":"splunk-e2e",
        "source_id":source,"alert_id":alert_row_id,"receipt_id":receipt_id});
    let (code, ready) = call(app.clone(), readiness_path.clone(), &pat, probe.clone()).await?;
    assert_eq!(code, 200, "{ready}");
    assert_eq!(ready["status"], "ready", "{ready}");
    assert_eq!(ready["root_id"], *entity);
    assert!(ready["document_version"].as_i64().unwrap() > 0 && ready.get("payload").is_none());
    for name in [
        "source_id",
        "receipt_id",
        "tenant_id",
        "alert_id",
        "source_instance",
    ] {
        let mut wrong = probe.clone();
        wrong[name] = json!(Uuid::new_v4());
        assert_eq!(
            call(app.clone(), readiness_path.clone(), &pat, wrong)
                .await?
                .0,
            404
        );
    }
    let (_, limited) =
        utopia_store::tokens::issue(&pool, user, "limited", "receipt_status", Some(&[kb]), None)
            .await?;
    assert_eq!(
        call(app.clone(), readiness_path.clone(), &limited, probe.clone())
            .await?
            .0,
        403
    );
    sqlx::query("UPDATE documents SET graph_status='queued' WHERE id=$1")
        .bind(document)
        .execute(&pool)
        .await?;
    let (_, stale) = call(app.clone(), readiness_path, &pat, probe).await?;
    assert_eq!(stale["status"], "incomplete");
    assert_eq!(stale["graph_ready"], false);
    assert!(stale["root_id"].is_null());
    sqlx::query("UPDATE documents SET graph_status='done' WHERE id=$1")
        .bind(document)
        .execute(&pool)
        .await?;
    let rpc_path = format!("/api/v1/kbs/{kb}/mcp");
    for tool in ["neighbors", "timeline"] {
        let (code, response) = call(
            app.clone(),
            rpc_path.clone(),
            &pat,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                   "params":{"name":tool,"arguments":{"entity":entity,"limit":5}}}),
        )
        .await?;
        assert_eq!(code, 200, "{response}");
        let result = &response["result"]["structuredContent"];
        assert_eq!(result["entity_id"], *entity);
        assert_eq!(result["tool"], tool);
        assert_eq!(result["kb_id"], json!(kb));
        for row in result["facts"].as_array().unwrap() {
            let fact_id: Uuid = row["id"].as_str().unwrap().parse()?;
            assert!(
                sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS(SELECT 1 FROM facts WHERE kb_id=$1 AND id=$2)"
                )
                .bind(kb)
                .bind(fact_id)
                .fetch_one(&pool)
                .await?
            );
        }
    }

    // Full supported relation flow, including a second revision under an
    // already-bound signature. No model/service or global worker is needed.
    let events: Value = serde_json::from_str(include_str!(
        "../../../../soorin/tests/fixtures/soc_native_materialization_v1.json"
    ))?;
    let app = router(state.clone(), &cfg);
    for event in events["events"].as_array().unwrap() {
        let (code, receipt) = call(
            app.clone(),
            format!("/api/v1/sources/{source}/knowledge-events"),
            "synthetic-only-token",
            event.clone(),
        )
        .await?;
        assert_eq!(code, 200, "{receipt}");
        let receipt_id: Uuid = receipt["receipt_id"].as_str().unwrap().parse()?;
        let pending = soc_ingestion::process(&state, receipt_id)
            .await
            .unwrap_err();
        assert!(utopia_core::is_deferred(&pending).is_some());
        let (_, before) = receipt_diagnostic(app.clone(), kb, receipt_id, &session).await?;
        let doc_id: Uuid = before["document"]["document_id"]
            .as_str()
            .unwrap()
            .parse()?;
        crate::pipeline::process_document(&state, doc_id).await?;
        crate::extraction::extract_document(&state, doc_id, Default::default()).await?;
        crate::soc_alignment::types(&pool, kb).await?;
        crate::soc_alignment::phrases(&pool, kb).await?;
        utopia_store::materialize::materialize(&pool, kb).await?;
        soc_ingestion::process(&state, receipt_id).await?;
        let (code, detail) = receipt_diagnostic(app.clone(), kb, receipt_id, &session).await?;
        assert_eq!(code, 200);
        assert_eq!(detail["status"], "bound");
        assert_eq!(
            detail["relations"].as_array().unwrap().len(),
            event["relations"].as_array().unwrap().len()
        );
        for relation in detail["relations"].as_array().unwrap() {
            assert_eq!(relation["binding"]["evidence_link_status"], true);
            assert_eq!(
                relation["binding"]["document_version"],
                detail["document"]["document_version"]
            );
            assert_eq!(relation["binding"]["expected_relation_key"], "observed_on");
        }
        assert!(matches!(
            receipt_diagnostic(app.clone(), other_kb, receipt_id, &session)
                .await?
                .0,
            403 | 404
        ));
    }
    // Reproduce a live statement with an already projected relation but a
    // missing typed citation. A full pass must restore exactly one copy.
    let pair: (Uuid, Uuid) = sqlx::query_as(
        "SELECT t.id,e.chunk_id FROM facts t JOIN fact_evidence e ON e.fact_id=t.id
         JOIN typed_fact_sources src ON src.fact_id=t.id
         JOIN fact_evidence se ON se.fact_id=src.statement_id AND se.chunk_id=e.chunk_id
         JOIN chunks c ON c.id=e.chunk_id WHERE t.kb_id=$1 AND t.invalidated_at IS NULL
           AND c.superseded_at IS NULL AND e.doc_version>1 LIMIT 1",
    )
    .bind(kb)
    .fetch_one(&pool)
    .await?;
    sqlx::query("DELETE FROM fact_evidence WHERE fact_id=$1 AND chunk_id=$2")
        .bind(pair.0)
        .bind(pair.1)
        .execute(&pool)
        .await?;
    for _ in 0..2 {
        utopia_store::materialize::materialize(&pool, kb).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM fact_evidence WHERE fact_id=$1 AND chunk_id=$2"
            )
            .bind(pair.0)
            .bind(pair.1)
            .fetch_one(&pool)
            .await?,
            1
        );
    }
    // Historical duplicate rows must be explicit conflicts in diagnostics,
    // never hidden behind LIMIT 1 or allowed to satisfy a typed edge by name.
    let latest = &events["events"][2];
    let alert = latest["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entity| entity["entity_type"] == "SecurityAlert")
        .unwrap();
    let key = alert["entity_id"].as_str().unwrap();
    sqlx::query("INSERT INTO entities(id,kb_id,canonical_name) VALUES($1,$2,$3)")
        .bind(Uuid::now_v7())
        .bind(kb)
        .bind(key)
        .execute(&pool)
        .await?;
    let receipt_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM soorin_ingestion_receipts WHERE kb_id=$1 AND payload->>'event_id'=$2",
    )
    .bind(kb)
    .bind(latest["event_id"].as_str())
    .fetch_one(&pool)
    .await?;
    let (_, conflicted) = receipt_diagnostic(app.clone(), kb, receipt_id, &session).await?;
    let entity = conflicted["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["canonical_key"] == key)
        .unwrap();
    assert_eq!(entity["identity_conflict"], "duplicate_live_entities");
    assert!(entity["entity_id"].is_null());
    assert_eq!(entity["candidate_count"], 2);
    let (_,resolution)=call(app.clone(),format!("/api/v1/kbs/{kb}/knowledge/resolve"),&session,
        json!({"tenant_id":"tenant-blue","source_system":"splunk","source_instance":"splunk-e2e",
        "entity_type":"SecurityAlert","authority_name":"soc_alert_row_id","source_identifier":"synthetic-B"})).await?;
    assert_eq!(resolution["status"], "ambiguous");
    assert_eq!(resolution["automatic"], false);
    assert!(resolution["candidates"][0]["entity_id"].is_null());
    assert!(conflicted["relations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["binding"]["evidence_link_status"] == false));
    {
        let path = std::env::var_os("AISOC_TKG_TEST_CURATED_CORPUS");
        let builtin = path.is_none();
        let corpus=match path {
            Some(path)=>std::fs::read_to_string(path)?,
            None=>(0..3).map(|i|json!({"profile":"agentic-soc.splunk-curated.v1","record":{
                "alert_row_id":format!("synthetic-efficiency-{i}"),"event_time":"2026-11-01T10:00:00Z",
                "title":"Synthetic replay","src_ip":if i==2{"192.0.2.21"}else{"192.0.2.20"}
            }}).to_string()).collect::<Vec<_>>().join("\n"),
        };
        let rate: u32 = std::env::var("SOORIN_QA_PER_HOUR")
            .unwrap_or_default()
            .parse()
            .unwrap_or_default();
        let trace = builtin || std::env::var_os("SOORIN_QA_TRACE").is_some();
        if trace {
            sqlx::query("INSERT INTO llm_settings(workspace_id,embed_base_url,embed_model,embed_dim) VALUES($1,$2,$3,1024)")
                .bind(ws).bind(provider.uri()).bind(utopia_llm::SOORIN_CPU_EMBED_MODEL).execute(&pool).await?;
            provider.reset().await;
            wiremock::Mock::given(wiremock::matchers::method("POST")).respond_with(|r: &wiremock::Request| {
                let body:Value=r.body_json().unwrap();
                let n=body["input"].as_array().unwrap().len();
                wiremock::ResponseTemplate::new(200).set_body_json(json!({"data":(0..n).map(|i|json!({"index":i,"embedding":vec![0.03125;1024]})).collect::<Vec<_>>()}))
            }).mount(&provider).await;
        }
        let started = std::time::Instant::now();
        let mut preview_ms = Vec::new();
        let mut ingest_ms = Vec::new();
        let mut materialization_ms = Vec::new();
        let mut context_ms = Vec::new();
        let materialize_limit: usize = std::env::var("AISOC_TKG_TEST_MATERIALIZE_LIMIT")
            .ok()
            .map(|value| value.parse())
            .transpose()?
            .unwrap_or(6);
        assert!((1..=1_000).contains(&materialize_limit));
        let mut admitted = 0;
        let mut replayed = 0;
        for (index, line) in corpus.lines().enumerate() {
            assert!(index < 1_000, "qualification corpus must be bounded");
            let due = if rate == 0 {
                0.0
            } else {
                index as f64 * 3600.0 / rate as f64
            };
            let delay = due - started.elapsed().as_secs_f64();
            if delay > 0.0 {
                tokio::time::sleep(std::time::Duration::from_secs_f64(delay)).await;
            }
            let late_ms = (started.elapsed().as_secs_f64() - due) * 1000.;
            let begin = std::time::Instant::now();
            let body: Value = serde_json::from_str(line)?;
            let row = &body["record"]["alert_row_id"];
            let phase = std::time::Instant::now();
            let (code, preview) = call(
                app.clone(),
                format!("/api/v1/sources/{source}/soc/preview"),
                "synthetic-only-token",
                body.clone(),
            )
            .await?;
            assert_eq!(code, 200, "corpus preview row {index}: {preview}");
            assert_eq!(preview["canonical_event"]["source_record_id"], *row);
            preview_ms.push(phase.elapsed().as_secs_f64() * 1000.0);
            let ingest_path = format!("/api/v1/sources/{source}/soc/ingest");
            let phase = std::time::Instant::now();
            let (code, receipt) = call(
                app.clone(),
                ingest_path.clone(),
                "synthetic-only-token",
                body.clone(),
            )
            .await?;
            assert_eq!(code, 200, "corpus ingest row {index}: {receipt}");
            assert_eq!(receipt["status"], "pending");
            ingest_ms.push(phase.elapsed().as_secs_f64() * 1000.0);
            admitted += 1;

            if index % 8 == 0 {
                let (code, duplicate) = call(
                    app.clone(),
                    ingest_path,
                    "synthetic-only-token",
                    body.clone(),
                )
                .await?;
                assert_eq!(code, 200);
                assert_eq!(duplicate["receipt_id"], receipt["receipt_id"]);
                assert_eq!(duplicate["replayed"], true);
                replayed += 1;
            }
            if index < materialize_limit {
                let phase = std::time::Instant::now();
                let receipt_id: Uuid = receipt["receipt_id"].as_str().unwrap().parse()?;
                let pending = soc_ingestion::process(&state, receipt_id)
                    .await
                    .unwrap_err();
                assert!(utopia_core::is_deferred(&pending).is_some());
                let (_, detail) = receipt_diagnostic(app.clone(), kb, receipt_id, &session).await?;
                let document: Uuid = detail["document"]["document_id"]
                    .as_str()
                    .unwrap()
                    .parse()?;
                crate::pipeline::process_document(&state, document).await?;
                let prepared = phase.elapsed().as_secs_f64() * 1000.;
                crate::extraction::extract_document(&state, document, Default::default()).await?;
                let extracted = phase.elapsed().as_secs_f64() * 1000.;
                crate::soc_alignment::types(&pool, kb).await?;
                crate::soc_alignment::phrases(&pool, kb).await?;
                utopia_store::materialize::materialize(&pool, kb).await?;
                soc_ingestion::process(&state, receipt_id).await?;
                let (_, detail) = receipt_diagnostic(app.clone(), kb, receipt_id, &session).await?;
                assert_eq!(detail["status"], "bound");
                materialization_ms.push(phase.elapsed().as_secs_f64() * 1000.0);
                let graph = begin.elapsed().as_secs_f64() * 1000.;
                if trace {
                    let job: utopia_store::jobs::Job=sqlx::query_as("SELECT id,kind,payload,attempts,max_attempts,now() AS locked_at FROM jobs WHERE kind='soc_reembed_document' AND payload->>'document_id'=$1")
                        .bind(document.to_string()).fetch_one(&pool).await?;
                    let embedding = std::time::Instant::now();
                    crate::dispatch(&state, &job).await?;
                    let semantic = begin.elapsed().as_secs_f64() * 1000.;
                    let embed_ms = embedding.elapsed().as_secs_f64() * 1000.;
                    let req = provider.received_requests().await.unwrap();
                    if builtin {
                        assert_eq!(req.len(), [1, 1, 2][index]);
                        let (_, proof) =
                            receipt_diagnostic(app.clone(), kb, receipt_id, &session).await?;
                        assert_eq!(proof["readiness"]["semantic_index_ready"], true);
                        assert_eq!(
                            proof["document"]["embedding_outcome"],
                            if index == 1 { "reused" } else { "stored" }
                        );
                    }
                    let inputs: Vec<String> = req
                        .iter()
                        .flat_map(|r| {
                            r.body_json::<Value>().unwrap()["input"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .map(|x| x.as_str().unwrap().to_string())
                                .collect::<Vec<_>>()
                        })
                        .collect();
                    if let Some(path) = std::env::var_os("SOORIN_QA_SYNTHETIC_REQUESTS") {
                        // Explicit offline test fixture export only, never provider headers.
                        let inputs: Vec<Value> = req
                            .iter()
                            .map(|r| r.body_json::<Value>().unwrap()["input"].clone())
                            .collect();
                        std::fs::write(path, serde_json::to_vec(&inputs)?)?;
                    }
                    let counts:Value=sqlx::query_scalar("SELECT jsonb_build_object('jobs',(SELECT jsonb_agg(kind ORDER BY kind) FROM jobs WHERE payload->>'document_id'=$1 OR id=(SELECT job_id FROM soorin_ingestion_receipts WHERE id=$2)),'chunks',count(*),'vectors',count(embedding),'bytes',sum(octet_length(text)),'entities',(SELECT count(*) FROM entities WHERE kb_id=$4),'facts',(SELECT count(*) FROM facts WHERE kb_id=$4)) FROM chunks WHERE document_id=$3 AND superseded_at IS NULL")
                        .bind(document.to_string()).bind(receipt_id).bind(document).bind(kb).fetch_one(&pool).await?;
                    assert_eq!(counts["vectors"], 1);
                    println!(
                        "TKG_TRACE {}",
                        json!({"i":index,"late":late_ms,"prepared":prepared,"extraction":extracted-prepared,"graph":graph,"semantic":semantic,"embed":embed_ms,"requests_total":req.len(),"items_total":inputs.len(),"chars_total":inputs.iter().map(|x|x.chars().count()).sum::<usize>(),"counts":counts})
                    );
                }
                let (code, resolved) = call(app.clone(), format!("/api/v1/kbs/{kb}/knowledge/resolve"), &pat,
                    json!({"tenant_id":"tenant-blue","source_system":"splunk","source_instance":"splunk-e2e",
                           "entity_type":"SecurityAlert","authority_name":"soc_alert_row_id","source_identifier":row})).await?;
                assert_eq!(code, 200, "{resolved}");
                assert_eq!(resolved["status"], "resolved");
                let phase = std::time::Instant::now();
                let (code, context) = call(app.clone(), format!("/api/v1/kbs/{kb}/knowledge/context"), &pat,
                    json!({"tenant_id":"tenant-blue","entity":resolved["candidates"][0]["entity_id"],"limit":5})).await?;
                assert_eq!(code, 200, "{context}");
                assert!(!context["facts"].as_array().unwrap().is_empty());
                context_ms.push(phase.elapsed().as_secs_f64() * 1000.0);
            }
        }
        assert!(admitted > 0);
        fn latency(samples: &mut [f64]) -> Value {
            samples.sort_by(f64::total_cmp);
            json!({"count":samples.len(),"mean":samples.iter().sum::<f64>()/samples.len() as f64,
                   "p99":samples[(samples.len()-1)*99/100],"p50":samples[samples.len()/2],
                   "p95":samples[(samples.len()-1)*95/100], "max":samples[samples.len()-1]})
        }
        println!(
            "TKG_CORPUS {}",
            json!({"admitted":admitted,"replays":replayed,
            "materialized":materialization_ms.len(),"elapsed_seconds":started.elapsed().as_secs_f64(),
            "preview_ms":latency(&mut preview_ms),"ingest_ms":latency(&mut ingest_ms),
            "materialization_ms":latency(&mut materialization_ms),"context_ms":latency(&mut context_ms)})
        );
        if builtin && materialize_limit >= 2 {
            // The curated projection uses internal identity keys and separate
            // known_as labels. Check both endpoints with a scoped reader.
            let address = "192.0.2.20";
            let (status, page) = call(
                app.clone(),
                format!("/api/v1/kbs/{kb}/search"),
                &pat,
                json!({"q":address,"top_k":2}),
            )
            .await?;
            assert_eq!(status, 200);
            assert_eq!(page["retrieval"]["score_type"], "exact_value");
            assert_ne!(
                page["results"][0]["document_id"],
                page["results"][1]["document_id"]
            );
            let (nodes, _) =
                utopia_store::graph::search_entities(&pool, kb, address, 20, 0, None).await?;
            let ips: Vec<_> = nodes
                .iter()
                .filter(|n| n.name == address && n.type_key.as_deref() == Some("ip_address"))
                .collect();
            assert_eq!(ips.len(), 2);
            let response = app
                .clone()
                .oneshot(
                    Request::get(format!("/api/v1/kbs/{kb}/entities/{}", ips[0].id))
                        .header("authorization", format!("Bearer {pat}"))
                        .body(Body::empty())?,
                )
                .await?;
            assert_eq!(response.status().as_u16(), 200);
            let detail: Value = serde_json::from_slice(
                &axum::body::to_bytes(response.into_body(), 1_000_000).await?,
            )?;
            assert_eq!(detail["same_name"].as_array().unwrap().len(), 1);
            assert_eq!(detail["same_name"][0]["id"], json!(ips[1].id));
            assert_ne!(ips[0].id, ips[1].id);
        }
    }
    // Simulate an older canonical projection of the same original source
    // record, admitted before the receiver knew about the new display alias.
    let curated = json!({"profile":"agentic-soc.splunk-curated.v1", "record":{
        "alert_row_id":"synthetic-curated-upgrade", "event_time":"2026-11-01T10:00:00Z",
        "source_revision_id":"rev-a", "title":"Synthetic replay", "src_ip":"192.0.2.8"}});
    let key = "synthetic-only-token";
    let (status, preview) = call(
        app.clone(),
        format!("/api/v1/sources/{source}/soc/preview"),
        key,
        curated.clone(),
    )
    .await?;
    assert_eq!(status, 200);
    let normalized = preview["canonical_event"].clone();
    let mut previous = normalized.clone();
    let alert = previous["entities"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["entity_type"] == "SecurityAlert")
        .expect("curated preview contains a SecurityAlert");
    assert_eq!(alert["aliases"], json!(["Synthetic replay"]));
    alert["aliases"] = json!([]);
    previous["content_checksum"] = json!(soc_ingestion::source_checksum(&previous)?);
    assert_ne!(previous["content_checksum"], normalized["content_checksum"]);
    let native_path = format!("/api/v1/sources/{source}/knowledge-events");
    let (status, original) = call(app.clone(), native_path.clone(), key, previous.clone()).await?;
    assert_eq!(status, 200);
    let curated_path = format!("/api/v1/sources/{source}/soc/ingest");
    let (left, right) = tokio::join!(
        call(app.clone(), curated_path.clone(), key, curated.clone()),
        call(app.clone(), curated_path.clone(), key, curated.clone())
    );
    for (status, replay) in [left?, right?] {
        assert_eq!(status, 200);
        assert_eq!(replay["receipt_id"], original["receipt_id"]);
        assert_eq!(replay["job_id"], original["job_id"]);
        assert_eq!(replay["replayed"], true);
    }
    let stored: Value =
        sqlx::query_scalar("SELECT payload FROM soorin_ingestion_receipts WHERE id = $1")
            .bind(original["receipt_id"].as_str().unwrap().parse::<Uuid>()?)
            .fetch_one(&pool)
            .await?;
    assert_eq!(stored, previous);
    // Two non-exact historical projections with the same original proof
    // must stop admission until an exact canonical receipt exists.
    let mut ambiguous = previous.clone();
    ambiguous["attributes"]["synthetic_projection"] = json!("historical-alternate");
    ambiguous["content_checksum"] = json!(soc_ingestion::source_checksum(&ambiguous)?);
    let (status, alternative) = call(app.clone(), native_path.clone(), key, ambiguous).await?;
    assert_eq!(status, 200);
    assert_ne!(alternative["receipt_id"], original["receipt_id"]);
    let (status, _) = call(app.clone(), curated_path.clone(), key, curated.clone()).await?;
    assert_eq!(status, 409);

    // Exact canonical admission is independent of the curated source proof.
    let (status, native) = call(app.clone(), native_path, key, normalized).await?;
    assert_eq!(status, 200);
    assert_ne!(native["receipt_id"], original["receipt_id"]);
    assert_eq!(native["replayed"], false);
    let (status, exact) = call(app.clone(), curated_path.clone(), key, curated.clone()).await?;
    assert_eq!(status, 200);
    assert_eq!(exact["receipt_id"], native["receipt_id"]);
    assert_eq!(exact["replayed"], true);

    let mut changed = curated.clone();
    changed["record"]["src_ip"] = json!("192.0.2.9");
    let (status, changed_source) = call(app.clone(), curated_path.clone(), key, changed).await?;
    assert_eq!(status, 200);
    assert_ne!(changed_source["receipt_id"], original["receipt_id"]);
    let mut revised = curated;
    revised["record"]["source_revision_id"] = json!("rev-b");
    let (status, changed_revision) = call(app.clone(), curated_path, key, revised).await?;
    assert_eq!(status, 200);
    assert_ne!(changed_revision["receipt_id"], original["receipt_id"]);
    assert_ne!(changed_revision["receipt_id"], changed_source["receipt_id"]);

    sqlx::query("DELETE FROM jobs WHERE payload->>'kb_id'=$1 OR payload->>'document_id' IN (SELECT id::text FROM documents WHERE kb_id=$2)")
        .bind(kb.to_string()).bind(kb).execute(&pool).await?;
    sqlx::query("DELETE FROM organizations WHERE id=$1")
        .bind(org)
        .execute(&pool)
        .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires an isolated disposable database and synthetic provisioner UUID"]
async fn workspace_provisioning_authority() -> anyhow::Result<()> {
    let url = utopia_store::test_db::url().expect("explicit disposable database");
    let parsed: sqlx::postgres::PgConnectOptions = url.parse()?;
    assert_eq!(parsed.get_database(), Some("soorin_provision_qa"));
    let pool = sqlx::PgPool::connect(&url).await?;
    utopia_store::db::migrate(&pool).await?;
    let f = setup_runtime(&pool).await?;
    let admin = std::env::var("UTOPIA_SOC_PROVISIONER_USER_ID")?.parse::<Uuid>()?;
    sqlx::query("INSERT INTO users(id,org_id,email,display_name,password_hash) VALUES($1,$2,$3,'test','unused')")
        .bind(admin).bind(f.org).bind(format!("{admin}@synthetic.invalid")).execute(&pool).await?;
    sqlx::query("INSERT INTO memberships(user_id,workspace_id,role) VALUES($1,$2,'admin')")
        .bind(admin)
        .bind(f.ws)
        .execute(&pool)
        .await?;
    utopia_core::secrets::init(utopia_core::secrets::generate_key());
    let app = router(f.state.clone(), &f.cfg);
    let jwt = crate::auth::issue_token(&f.state, admin)?;
    let other = crate::auth::issue_token(&f.state, f.user)?;
    let put = |path: String, body: Value, session: &str| {
        let request = Request::put(path)
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {session}"))
            .body(Body::from(body.to_string()))
            .unwrap();
        let app = app.clone();
        async move {
            let res = app.oneshot(request).await.unwrap();
            let status = res.status().as_u16();
            let data = to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
            (
                status,
                serde_json::from_slice::<Value>(&data).unwrap_or_default(),
            )
        }
    };
    let soc = Uuid::now_v7();
    let path = format!("/api/v1/workspaces/{}/soc/kbs/{soc}", f.ws);
    let body = json!({"name":"Synthetic workspace"});
    assert_eq!(put(path.clone(), body.clone(), &other).await.0, 403);
    let (a, b) = tokio::join!(
        put(path.clone(), body.clone(), &jwt),
        put(path.clone(), body.clone(), &jwt)
    );
    assert_eq!(a.0, 200);
    assert_eq!(a, b);
    let kb = a.1["kb_id"].as_str().unwrap();
    let second = put(
        format!("/api/v1/workspaces/{}/soc/kbs/{}", f.ws, Uuid::now_v7()),
        body.clone(),
        &jwt,
    )
    .await;
    assert_eq!(second.0, 200);
    assert_ne!(second.1["kb_id"], kb);
    let kb_id = kb.parse::<Uuid>()?;
    let set_destination_label = |label: &'static str| {
        sqlx::query("UPDATE relation_types SET label=$2 WHERE kb_id=$1 AND key='destination_address'")
            .bind(kb_id).bind(label).execute(&pool)
    };
    set_destination_label("destinationAddress").await?;
    assert_eq!(put(path.clone(), body.clone(), &jwt).await.1["code"], "kb_ontology_conflict");
    set_destination_label("destination address").await?;
    let endpoint = format!("/api/v1/kbs/{kb}/soc/workspaces/{soc}/sources");
    let first = format!("{endpoint}/{}", Uuid::now_v7());
    let active = json!({"active":true});
    let source = put(first.clone(), active.clone(), &jwt).await;
    assert_eq!(source.0, 200);
    let replay = put(first.clone(), active.clone(), &jwt).await;
    assert!(replay == source);
    let peer = put(
        format!("{endpoint}/{}", Uuid::now_v7()),
        active.clone(),
        &jwt,
    )
    .await;
    assert_eq!(peer.0, 200);
    assert_ne!(peer.1["source_id"], source.1["source_id"]);
    assert_eq!(
        put(
            first.replace(&soc.to_string(), &Uuid::now_v7().to_string()),
            active,
            &jwt
        )
        .await
        .0,
        404
    );
    let id = source.1["source_id"].as_str().unwrap();
    let token = source.1["ingest_token"].as_str().unwrap();
    let preview = format!("/api/v1/sources/{id}/soc/preview");
    let curated = json!({"profile":"agentic-soc.splunk-curated.v1","record":{"alert_row_id":"synthetic-preview","event_time":"2026-11-01T10:00:00Z","host":"host.example"}});
    assert_eq!(
        call(app.clone(), preview.clone(), token, curated.clone())
            .await?
            .0,
        200
    );
    assert_eq!(
        call(
            app.clone(),
            format!("/api/v1/sources/{id}/statements"),
            token,
            json!({})
        )
        .await?
        .0,
        403
    );
    assert_eq!(put(first, json!({"active":false}), &jwt).await.0, 200);
    assert_eq!(call(app.clone(), preview, token, curated).await?.0, 404);
    sqlx::query("UPDATE knowledge_bases SET visibility='restricted' WHERE id=$1")
        .bind(f.kb)
        .execute(&pool)
        .await?;
    sqlx::query("INSERT INTO kb_members(kb_id,user_id,role) VALUES($1,$2,'admin')")
        .bind(f.kb)
        .bind(admin)
        .execute(&pool)
        .await?;
    let adopt_workspace = Uuid::now_v7();
    let adopt = format!("/api/v1/workspaces/{}/soc/kbs/{adopt_workspace}", f.ws);
    let mut legacy = json!({"name":"existing","existing":{"kb_id":f.kb,"source_id":f.source,"tenant_id":"wrong","source_system":"splunk","source_instance":"splunk-e2e"}});
    assert_eq!(put(adopt.clone(), legacy.clone(), &jwt).await.0, 409);
    legacy["existing"]["tenant_id"] = json!("tenant-blue");
    for field in ["kb_id", "source_id"] {
        let mut wrong = legacy.clone();
        wrong["existing"][field] = json!(Uuid::now_v7());
        assert!(matches!(put(adopt.clone(), wrong, &jwt).await.0, 403 | 404 | 409));
    }
    for row in crate::soc_alignment::vocabulary()["relation_types"].as_array().unwrap() {
        if row["key"] == "destination_address" {
            continue;
        }
        let label = row["label"].as_str().unwrap();
        sqlx::query("UPDATE relation_types SET label=$3 WHERE kb_id=$1 AND key=$2")
            .bind(f.kb).bind(row["key"].as_str().unwrap())
            .bind(utopia_store::ontology::lower_camel(label)).execute(&pool).await?;
    }
    // New managed KBs must still reject a missing canonical relation.
    sqlx::query("UPDATE relation_types SET key='unreviewed_address' WHERE kb_id=$1 AND key='destination_address'")
        .bind(kb_id).execute(&pool).await?;
    let conflict = put(path.clone(), body.clone(), &jwt).await;
    assert_eq!(conflict.0, 409);
    assert_eq!(conflict.1["code"], "kb_ontology_conflict");
    sqlx::query("UPDATE relation_types SET key='destination_address' WHERE kb_id=$1 AND key='unreviewed_address'")
        .bind(kb_id).execute(&pool).await?;

    // Legacy adoption must reject an incompatible existing destination.
    sqlx::query("UPDATE relation_types SET label='unreviewed label' WHERE kb_id=$1 AND key='destination_address'")
        .bind(f.kb).execute(&pool).await?;
    let conflict = put(adopt.clone(), legacy.clone(), &jwt).await;
    assert_eq!(conflict.0, 409);
    assert_eq!(conflict.1["code"], "kb_ontology_conflict");
    sqlx::query("UPDATE relation_types SET label='destination address' WHERE kb_id=$1 AND key='destination_address'")
        .bind(f.kb).execute(&pool).await?;
    let relation: Uuid = sqlx::query_scalar("SELECT id FROM relation_types WHERE kb_id=$1 AND key='destination_address'")
        .bind(f.kb).fetch_one(&pool).await?;
    for table in ["relation_type_domains", "relation_type_ranges"] {
        let entity: Uuid = sqlx::query_scalar(&format!("DELETE FROM {table} WHERE relation_type_id=$1 AND entity_type_id=(SELECT min(entity_type_id::text)::uuid FROM {table} WHERE relation_type_id=$1) RETURNING entity_type_id"))
            .bind(relation).fetch_one(&pool).await?;
        assert_eq!(put(adopt.clone(), legacy.clone(), &jwt).await.1["code"], "kb_ontology_conflict");
        sqlx::query(&format!("INSERT INTO {table}(relation_type_id,entity_type_id) VALUES($1,$2)"))
            .bind(relation).bind(entity).execute(&pool).await?;
    }
    sqlx::query("UPDATE relation_types SET temporal='state' WHERE id=$1").bind(relation).execute(&pool).await?;
    assert_eq!(put(adopt.clone(), legacy.clone(), &jwt).await.1["code"], "kb_ontology_conflict");
    sqlx::query("UPDATE relation_types SET temporal='event' WHERE id=$1").bind(relation).execute(&pool).await?;

    // Reproduce the historical importer-created ontology: camelCase labels,
    // full projected axioms and the built-in known_as attribute, but no
    // destination_address extension yet.
    for row in crate::soc_alignment::vocabulary()["relation_types"].as_array().unwrap() {
        if row["key"] == "destination_address" {
            continue;
        }
        let key = row["key"].as_str().unwrap();
        let cardinality = row["cardinality"].as_str().unwrap();
        sqlx::query(
            "UPDATE relation_types SET description=$3, functional=$4,
             inverse_functional=$5, is_symmetric=$6 WHERE kb_id=$1 AND key=$2",
        )
        .bind(f.kb)
        .bind(key)
        .bind(row["description"].as_str().unwrap())
        .bind(matches!(cardinality, "many_to_one" | "many_to_one_at_time"))
        .bind(cardinality == "one_to_many")
        .bind(row["inverse"] == row["key"])
        .execute(&pool)
        .await?;
        if let Some(inverse) = row["inverse"].as_str() {
            sqlx::query(
                "UPDATE relation_types SET inverse_of=(
                   SELECT id FROM relation_types WHERE kb_id=$1 AND key=$3)
                 WHERE kb_id=$1 AND key=$2",
            )
            .bind(f.kb)
            .bind(key)
            .bind(inverse)
            .execute(&pool)
            .await?;
        }
    }
    let known_as = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO relation_types(id,kb_id,key,label,kind,datatype,temporal,builtin,description)
         VALUES($1,$2,'known_as','known as','attribute','text','state',true,'A historical name attribute.')",
    )
    .bind(known_as)
    .bind(f.kb)
    .execute(&pool)
    .await?;
    let before_relations: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(r) ORDER BY r.id) FROM relation_types r
         WHERE r.kb_id=$1 AND r.key<>'destination_address'",
    )
    .bind(f.kb)
    .fetch_one(&pool)
    .await?;
    let before_entities: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(e) ORDER BY e.id) FROM entity_types e WHERE e.kb_id=$1",
    )
    .bind(f.kb)
    .fetch_one(&pool)
    .await?;
    sqlx::query("DELETE FROM relation_types WHERE kb_id=$1 AND key='destination_address'")
        .bind(f.kb)
        .execute(&pool)
        .await?;
    let missing_destination: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM relation_types WHERE kb_id=$1 AND key='destination_address'",
    )
    .bind(f.kb)
    .fetch_one(&pool)
    .await?;
    assert_eq!(missing_destination, 0);
    sqlx::query("UPDATE relation_types SET temporal='state' WHERE kb_id=$1 AND key='observed_on'")
        .bind(f.kb)
        .execute(&pool)
        .await?;
    let invalid_base = put(adopt.clone(), legacy.clone(), &jwt).await;
    assert_eq!(invalid_base.0, 409);
    assert_eq!(invalid_base.1["code"], "kb_ontology_conflict");
    let untouched_destination: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM relation_types WHERE kb_id=$1 AND key='destination_address'",
    )
    .bind(f.kb)
    .fetch_one(&pool)
    .await?;
    assert_eq!(untouched_destination, 0);
    let mapped_after_conflict: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM soorin_workspace_kbs WHERE soc_workspace=$1",
    )
    .bind(adopt_workspace)
    .fetch_one(&pool)
    .await?;
    assert_eq!(mapped_after_conflict, 0);
    sqlx::query("UPDATE relation_types SET temporal='event' WHERE kb_id=$1 AND key='observed_on'")
        .bind(f.kb)
        .execute(&pool)
        .await?;

    let adopted = put(adopt.clone(), legacy.clone(), &jwt).await;
    assert_eq!(adopted.0, 200);
    assert_eq!(adopted.1["kb_id"], json!(f.kb));
    let destination: (String, String, String) = sqlx::query_as(
        "SELECT label,temporal,kind FROM relation_types
         WHERE kb_id=$1 AND key='destination_address'",
    )
    .bind(f.kb)
    .fetch_one(&pool)
    .await?;
    assert_eq!(
        destination,
        (
            "destination address".into(),
            "event".into(),
            "relation".into()
        )
    );
    let destination_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM relation_types WHERE kb_id=$1 AND key='destination_address'",
    )
    .bind(f.kb)
    .fetch_one(&pool)
    .await?;
    let domains: Vec<String> = sqlx::query_scalar(
        "SELECT e.key::text FROM relation_type_domains d
         JOIN entity_types e ON e.id=d.entity_type_id AND e.kb_id=$2
         WHERE d.relation_type_id=$1 ORDER BY e.key",
    )
    .bind(destination_id)
    .bind(f.kb)
    .fetch_all(&pool)
    .await?;
    assert_eq!(
        domains,
        vec!["security_alert", "security_event", "splunk_notable"]
    );
    let ranges: Vec<String> = sqlx::query_scalar(
        "SELECT e.key::text FROM relation_type_ranges d
         JOIN entity_types e ON e.id=d.entity_type_id AND e.kb_id=$2
         WHERE d.relation_type_id=$1 ORDER BY e.key",
    )
    .bind(destination_id)
    .bind(f.kb)
    .fetch_all(&pool)
    .await?;
    assert_eq!(ranges, vec!["ip_address"]);
    let after_relations: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(r) ORDER BY r.id) FROM relation_types r
         WHERE r.kb_id=$1 AND r.key<>'destination_address'",
    )
    .bind(f.kb)
    .fetch_one(&pool)
    .await?;
    assert_eq!(before_relations, after_relations);
    let after_entities: Value = sqlx::query_scalar(
        "SELECT jsonb_agg(to_jsonb(e) ORDER BY e.id) FROM entity_types e WHERE e.kb_id=$1",
    )
    .bind(f.kb)
    .fetch_one(&pool)
    .await?;
    assert_eq!(before_entities, after_entities);
    let preserved_name: (String, bool, String) = sqlx::query_as(
        "SELECT label,builtin,kind FROM relation_types WHERE kb_id=$1 AND key='known_as'",
    )
    .bind(f.kb)
    .fetch_one(&pool)
    .await?;
    assert_eq!(
        preserved_name,
        ("known as".into(), true, "attribute".into())
    );
    assert_eq!(put(adopt.clone(), legacy.clone(), &jwt).await, adopted);
    let destination_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM relation_types WHERE kb_id=$1 AND key='destination_address'",
    )
    .bind(f.kb)
    .fetch_one(&pool)
    .await?;
    assert_eq!(destination_rows, 1);
    legacy["existing"]["connector_id"] = json!(Uuid::now_v7());
    assert_eq!(put(adopt, legacy, &jwt).await.0, 409);
    let unchanged: String = sqlx::query_scalar("SELECT ingest_token FROM sources WHERE id=$1")
        .bind(f.source).fetch_one(&pool).await?;
    assert_eq!(unchanged, "synthetic-only-token");
    assert_eq!(put(format!("/api/v1/workspaces/{}/soc/kbs/{}", f.ws, Uuid::now_v7()),
        json!({"name":"Disabled fixture","active":false}), &jwt).await.0, 404);
    Ok(())
}
