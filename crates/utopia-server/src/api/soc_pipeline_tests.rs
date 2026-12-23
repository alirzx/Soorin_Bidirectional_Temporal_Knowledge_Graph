//! Loopback-only synthetic HTTP qualification, never compiled into the product.
use super::*;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "owns an empty soorin_pipeline_qa DB and optional pinned loopback model servers"]
async fn structural_pipeline_http() -> anyhow::Result<()> {
    let url = utopia_store::test_db::url().expect("explicit local database");
    let parsed: sqlx::postgres::PgConnectOptions = url.parse()?;
    assert_eq!(parsed.get_host(), "127.0.0.1");
    assert_eq!(parsed.get_database(), Some("soorin_pipeline_qa"));
    let pool = sqlx::PgPool::connect(&url).await?;
    let owner = utopia_store::jobs::worker_owner(&pool).await?;
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT NOT EXISTS(SELECT FROM jobs) AND NOT EXISTS(SELECT FROM knowledge_bases)"
        )
        .fetch_one(&pool)
        .await?
    );
    let mode = std::env::var("SOORIN_QA_PROVIDER")?;
    let real = mode == "pinned";
    let provision = mode == "provision";
    let soc = mode == "soc" || provision;
    let provider = if real {
        assert!(std::env::var_os("UTOPIA_MODEL_TEST_MODE").is_none());
        None
    } else {
        assert!(mode == "mock" || soc);
        let mock = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .respond_with(
                wiremock::ResponseTemplate::new(200)
                    .set_body_json(json!({"data":[{"index":0,"embedding":vec![0.03125;1024]}]})),
            )
            .mount(&mock)
            .await;
        Some(mock)
    };
    let embed = provider
        .as_ref()
        .map(|m| m.uri())
        .unwrap_or_else(|| "http://127.0.0.1:58460/v1".to_string());
    let scopes: Vec<[Uuid; 3]> = serde_json::from_str(&std::env::var("SOORIN_QA_BINDINGS")?)?;
    assert_eq!(scopes.len(), 2);
    let mut access = vec![];
    let mut fixtures = vec![];
    for (i, ids) in scopes.into_iter().enumerate() {
        let f = setup_scoped_runtime(&pool, ids).await?;
        let key = Uuid::new_v4().to_string();
        let tenant = format!("tenant-qa-{i}");
        sqlx::query("UPDATE sources SET ingest_token=$1 WHERE id=$2")
            .bind(&key)
            .bind(f.source)
            .execute(&pool)
            .await?;
        sqlx::query("UPDATE soorin_kb_tenants SET tenant_id=$1 WHERE kb_id=$2")
            .bind(&tenant)
            .bind(f.kb)
            .execute(&pool)
            .await?;
        let (_, pat) =
            utopia_store::tokens::issue(&pool, f.user, "QA", "read", Some(&[f.kb]), None).await?;
        sqlx::query("INSERT INTO llm_settings(workspace_id,embed_base_url,embed_model,embed_dim) VALUES($1,$2,$3,1024)")
            .bind(f.ws).bind(&embed).bind(utopia_llm::SOORIN_CPU_EMBED_MODEL).execute(&pool).await?;
        if real {
            sqlx::query("INSERT INTO soorin_workspace_runtime(workspace_id,reranker) VALUES($1,$2)")
            .bind(f.ws).bind(json!({"enabled":true,"base_url":"http://127.0.0.1:58461","model":"BAAI/bge-reranker-v2-m3@953dc6f6f85a1b2dbfca4c34a2796e7dde08d41e","fallback":true})).execute(&pool).await?;
        }
        let mut entry = json!({"kb":f.kb,"source":f.source,"tenant":tenant,"read":pat,"push":key});
        if soc {
            let (_, status) = utopia_store::tokens::issue(
                &pool,
                f.user,
                "QA status",
                "receipt_status",
                Some(&[f.kb]),
                None,
            )
            .await?;
            entry["status"] = json!(status);
        }
        access.push(entry);
        fixtures.push(f);
    }
    let st = fixtures[0].state.clone();
    if provision {
        let admin = std::env::var("UTOPIA_SOC_PROVISIONER_USER_ID")?.parse::<Uuid>()?;
        let f = &fixtures[0];
        sqlx::query("INSERT INTO users(id,org_id,email,display_name,password_hash) VALUES($1,$2,'test@synthetic.invalid','test','unused')")
            .bind(admin).bind(f.org).execute(&pool).await?;
        sqlx::query("INSERT INTO memberships(user_id,workspace_id,role) VALUES($1,$2,'admin')")
            .bind(admin)
            .bind(f.ws)
            .execute(&pool)
            .await?;
        utopia_core::secrets::init(utopia_core::secrets::generate_key());
        access = vec![json!({"workspace":f.ws,"session":crate::auth::issue_token(&st,admin)?})];
    }
    let app = router(st.clone(), &fixtures[0].cfg);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let http = tokio::spawn(async move { axum::serve(listener, app).await });
    let capacity = st.worker_concurrency.clone();
    capacity.store(if provision { 1 } else { 4 }, Ordering::Release);
    let begin = Instant::now();
    let worker = tokio::spawn(utopia_store::jobs::run_worker(
        pool.clone(),
        owner,
        capacity.clone(),
        move |job| {
            let state = st.clone();
            async move {
                let at = begin.elapsed().as_millis();
                let result = crate::dispatch(&state, &job).await;
                println!(
                    "QA_JOB {}",
                    json!({"id":job.id,"kind":job.kind,"start":at,"finish":begin.elapsed().as_millis(),"ok":result.is_ok(),
                "deferred":result.as_ref().err().is_some_and(|e|utopia_core::is_deferred(e).is_some())})
                );
                result
            }
        },
    ));
    let mut driver = if soc {
        let mut cmd = tokio::process::Command::new(std::env::var("SOORIN_QA_API_PYTHON")?);
        cmd.env("PYTHONPATH", std::env::var("SOORIN_QA_API_ROOT")?)
            .args(["-u", "-m", "soorin.ops.pipeline_soc"]);
        cmd
    } else {
        let mut cmd = tokio::process::Command::new("python3");
        cmd.args(["-u", "-S", "-m", "soorin.ops.pipeline_http"]);
        cmd
    };
    let mut child = driver
        .current_dir(
            std::env::var_os("UTOPIA_SOC_PYTHON_ROOT")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")),
        )
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .stdin(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(
            &json!({"access":access,"port":port,"real":real,"provision":provision}),
        )?)
        .await?;
    let mut guard = false;
    let mut exit = None;
    let mut ended = None;
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        if exit.is_none() {
            exit = child.try_wait()?;
        }
        if exit.is_some() && ended.is_none() {
            ended = Some(Instant::now());
        }
        let stats:Value=sqlx::query_scalar("SELECT jsonb_build_object(
            'receipts',count(*),'bound',count(*) FILTER(WHERE status='bound'),
            'bad',count(*) FILTER(WHERE status='quarantined'),
            'pending',count(*) FILTER(WHERE status<>'bound'),
            'oldest',coalesce(extract(epoch from now()-min(created_at) FILTER(WHERE status<>'bound')),0),
            'failed',(SELECT count(*) FROM jobs WHERE status='failed'),
            'active',(SELECT count(*) FROM jobs WHERE status IN ('queued','running')),
            'vectors',(SELECT count(embedding) FROM chunks WHERE superseded_at IS NULL),
            'reused',(SELECT count(*) FROM soorin_soc_embedding_work WHERE outcome='reused'),
            'latency',percentile_cont(ARRAY[0.5,0.95,0.99]) WITHIN GROUP (ORDER BY extract(epoch FROM updated_at-created_at)*1000) FILTER(WHERE status='bound')
        ) FROM soorin_ingestion_receipts").fetch_one(&pool).await?;
        println!("QA_STATE {} {}", begin.elapsed().as_millis(), stats);
        if exit.is_some() && stats["active"] == 0 {
            break;
        }
        if exit.is_none()
            && (stats["bad"] != 0
                || stats["failed"] != 0
                || stats["pending"].as_u64().unwrap() > 64
                || stats["active"].as_u64().unwrap() > 192
                || stats["oldest"].as_f64().unwrap() > 90.)
        {
            println!("QA_STOP integrity, queue or age guard");
            guard = true;
            child.kill().await?;
        }
        if ended.is_some_and(|t| t.elapsed() > Duration::from_secs(120)) {
            guard = true;
            break;
        }
    }
    capacity.store(0, Ordering::Release);
    tokio::time::timeout(Duration::from_secs(60), worker).await???;
    http.abort();
    assert!(
        !guard && exit.is_some_and(|s| s.success()),
        "qualification stopped, inspect QA_STATE"
    );
    Ok(())
}
