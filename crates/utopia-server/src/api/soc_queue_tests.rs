//! Opt-in worker qualification against an empty, disposable local database.
use super::*;

#[tokio::test]
#[ignore = "owns the queue in a dedicated empty local database"]
async fn efficiency_queue_replay() -> anyhow::Result<()> {
    use std::{
        sync::atomic::Ordering,
        time::{Duration, Instant},
    };
    let url = utopia_store::test_db::url().expect("explicit local database");
    let parsed: sqlx::postgres::PgConnectOptions = url.parse()?;
    assert_eq!(parsed.get_host(), "127.0.0.1");
    assert_eq!(parsed.get_database(), Some("soorin_efficiency_qa"));
    let pool = sqlx::PgPool::connect(&url).await?;
    let owner = utopia_store::jobs::worker_owner(&pool).await?;
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT NOT EXISTS(SELECT FROM jobs) AND NOT EXISTS(SELECT FROM knowledge_bases)"
        )
        .fetch_one(&pool)
        .await?
    );
    let RuntimeFixture {
        ws,
        kb,
        user,
        source,
        state,
        cfg,
        dir: _dir,
        ..
    } = setup_runtime(&pool).await?;
    let app = router(state.clone(), &cfg);
    let (_, pat) =
        utopia_store::tokens::issue(&pool, user, "QA", "read", Some(&[kb]), None).await?;
    let provider = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .respond_with(
            wiremock::ResponseTemplate::new(200)
                .set_body_json(json!({"data":[{"index":0,"embedding":vec![0.03125;1024]}]})),
        )
        .mount(&provider)
        .await;
    sqlx::query("INSERT INTO llm_settings(workspace_id,embed_base_url,embed_model,embed_dim) VALUES($1,$2,$3,1024)")
        .bind(ws).bind(provider.uri()).bind(utopia_llm::SOORIN_CPU_EMBED_MODEL).execute(&pool).await?;
    let capacity = state.worker_concurrency.clone();
    capacity.store(2, Ordering::Release);
    let start = Instant::now();
    let worker = tokio::spawn(utopia_store::jobs::run_worker(
        pool.clone(),
        owner,
        capacity.clone(),
        move |job| {
            let st = state.clone();
            async move {
                let at = start.elapsed().as_millis();
                let result = crate::dispatch(&st, &job).await;
                println!(
                    "TKG_JOB {}",
                    json!({"id":job.id,"kind":job.kind,"attempt":job.attempts,"start":at,
                "finish":start.elapsed().as_millis(),"ok":result.is_ok(),
                "deferred":result.as_ref().err().is_some_and(|e|utopia_core::is_deferred(e).is_some())})
                );
                result
            }
        },
    ));
    let mut receipts = Vec::new();
    let rate: u32 = std::env::var("SOORIN_QA_PER_HOUR")
        .unwrap_or_else(|_| "5000".into())
        .parse()?;
    assert!((1000..=10000).contains(&rate));
    let corpus = std::fs::read_to_string(
        std::env::var_os("AISOC_TKG_TEST_CURATED_CORPUS").expect("synthetic QA corpus"),
    )?;
    assert!((1..=64).contains(&corpus.lines().count()));
    for (i, line) in corpus.lines().enumerate() {
        let due = Duration::from_secs_f64(i as f64 * 3600. / rate as f64);
        tokio::time::sleep(due.saturating_sub(start.elapsed())).await;
        let body: Value = serde_json::from_str(line)?;
        let at = start.elapsed();
        let (code, receipt) = call(
            app.clone(),
            format!("/api/v1/sources/{source}/soc/ingest"),
            "synthetic-only-token",
            body.clone(),
        )
        .await?;
        assert_eq!(code, 200);
        let id = receipt["receipt_id"].as_str().unwrap().parse::<Uuid>()?;
        receipts.push((id, body["record"]["alert_row_id"].clone()));
        let backlog: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM soorin_ingestion_receipts WHERE kb_id=$1 AND status<>'bound'",
        )
        .bind(kb)
        .fetch_one(&pool)
        .await?;
        println!(
            "TKG_ADMIT {}",
            json!({"index":i,"late":at.saturating_sub(due).as_millis(),"elapsed":(start.elapsed()-at).as_millis(),"backlog":backlog})
        );
    }
    loop {
        let summary:Value=sqlx::query_scalar("SELECT jsonb_build_object(
            'bound',(SELECT count(*) FROM soorin_ingestion_receipts WHERE status='bound'),
            'failed',(SELECT count(*) FROM jobs WHERE status='failed'),
            'active',(SELECT count(*) FROM jobs WHERE status IN ('queued','running')),
            'jobs',(SELECT jsonb_object_agg(kind,n) FROM (SELECT kind,count(*) n FROM jobs GROUP BY kind) j),
            'vectors',(SELECT count(embedding) FROM chunks WHERE superseded_at IS NULL),
            'budget_bytes',(SELECT sum(pg_column_size(w)) FROM soorin_soc_embedding_work w),
            'reused',(SELECT count(*) FROM soorin_soc_embedding_work WHERE outcome='reused'),
            'bound_ms',(SELECT percentile_cont(ARRAY[0.5,0.95,0.99]) WITHIN GROUP (ORDER BY extract(epoch FROM updated_at-created_at)*1000) FROM soorin_ingestion_receipts WHERE status='bound')
        )").fetch_one(&pool).await?;
        if summary["active"] == 0 || start.elapsed() > Duration::from_secs(90) {
            println!(
                "TKG_QUEUE {}",
                json!({"summary":summary,"wall_ms":start.elapsed().as_millis(),"requests":provider.received_requests().await.unwrap().len()})
            );
            assert_eq!(summary["failed"], 0);
            assert_eq!(summary["bound"], receipts.len());
            assert_eq!(summary["vectors"], receipts.len());
            assert_eq!(summary["active"], 0);
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    capacity.store(0, Ordering::Release);
    tokio::time::timeout(Duration::from_secs(10), worker).await???;
    // Only observed destination fields are directional. Count evidence by
    // document so that distinct occurrences sharing an IP cannot mask loss.
    let destinations:i64=sqlx::query_scalar(
        "SELECT count(DISTINCT e.document_id) FROM facts f JOIN fact_evidence e ON e.fact_id=f.id
         JOIN relation_types r ON r.id=f.predicate_id WHERE f.kb_id=$1 AND r.key='destination_address'
         AND f.invalidated_at IS NULL").bind(kb).fetch_one(&pool).await?;
    let expected = corpus
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|v| v["record"]["dest_ip"].is_string())
        .count();
    assert!(destinations as usize >= expected);
    for (id, row) in receipts {
        let (code,response)=call(app.clone(),format!("/api/v1/kbs/{kb}/knowledge/readiness"),&pat,
            json!({"tenant_id":"tenant-blue","source_system":"splunk","source_instance":"splunk-e2e","source_id":source,"alert_id":row,"receipt_id":id})).await?;
        assert_eq!(code, 200);
        assert_eq!(response["graph_ready"], true);
        assert_eq!(response["semantic_index_ready"], true);
    }
    Ok(())
}
