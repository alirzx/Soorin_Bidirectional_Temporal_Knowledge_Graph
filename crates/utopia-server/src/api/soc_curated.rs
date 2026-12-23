//! Bounded local adapters to the existing Python contract. No duplicate normalizer.
use crate::{error::ApiResult, state::AppState};
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::HeaderMap,
    Json,
};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use utopia_core::AppError;
use uuid::Uuid;

#[path = "soc_ner.rs"]
pub(crate) mod ner;
const LIMIT: usize = 1024 * 1024;

async fn normalize(
    state: &AppState,
    source_id: Uuid,
    headers: &HeaderMap,
    raw: Bytes,
) -> ApiResult<Value> {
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
    if raw.len() > LIMIT {
        return Err(AppError::Validation("soc_input_too_large".into()).into());
    }
    let (tenant, system, instance): (String, String, String) = sqlx::query_as(
        "SELECT tenant_id,source_system,source_instance FROM soorin_effective_source_authorities e WHERE source_id=$1 AND NOT EXISTS(SELECT 1 FROM soorin_workspace_kbs w WHERE w.kb_id=e.kb_id AND NOT w.active) AND NOT EXISTS(SELECT 1 FROM soorin_source_authorities a WHERE a.source_id=e.source_id AND NOT a.active)",
    )
    .bind(source_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(AppError::NotFound)?;
    // Preserve original JSON bytes for Python's duplicate-key validation.
    // The public envelope has only profile + record; scope is server supplied.
    if system != "splunk" {
        return Err(AppError::Validation("unsupported_source_profile".into()).into());
    }
    let raw = String::from_utf8(raw.to_vec())
        .map_err(|_| AppError::Validation("soc_input_must_be_utf8".into()))?;
    let scope = json!({"tenant_id":tenant,"source_system":system,"source_instance":instance});
    let mut slot = state
        .normalizers
        .iter()
        .find_map(|s| s.try_lock().ok())
        .ok_or_else(|| AppError::Conflict("soc_normalizer_busy".into()))?;
    let python_root = std::env::var_os("UTOPIA_SOC_PYTHON_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            if cfg!(test) {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
            } else {
                std::path::PathBuf::from("/app")
            }
        });
    let input = serde_json::to_vec(&json!({"http_body":raw,"scope":scope}))
        .map_err(|_| fault("normalizer_protocol_error"))?;
    let mut command = tokio::process::Command::new("python3");
    command
        .args(["-S", "-m", "soorin.ops.http_adapter", "--worker"])
        .env("PYTHONPATH", python_root)
        .env("PYTHONDONTWRITEBYTECODE", "1");
    let mut preview = run_adapter(
        &mut slot,
        command,
        &input,
        std::time::Duration::from_secs(10),
    )
    .await?;
    preview["knowledge_base_id"] = json!(source.kb_id);
    preview["source_id"] = json!(source_id);
    Ok(preview)
}

fn fault(category: &'static str) -> AppError {
    let correlation = Uuid::new_v4();
    tracing::error!(%correlation, category, "SOC adapter failed");
    AppError::Other(super::super::error::NormalizerFault(category, correlation).into())
}

// Own the child across the await. Cancellation, timeout and any bad frame
// drop and kill it, so no later caller can read a previous response.
async fn run_adapter(
    slot: &mut Option<tokio::process::Child>,
    mut command: tokio::process::Command,
    input: &[u8],
    timeout: std::time::Duration,
) -> Result<Value, AppError> {
    let mut child = match slot.take() {
        Some(child) => child,
        _ => command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| fault("process_spawn_failure"))?,
    };
    tokio::time::timeout(timeout, async {
        let stdin = child
            .stdin
            .as_mut()
            .ok_or_else(|| fault("normalizer_protocol_error"))?;
        let stdout = child
            .stdout
            .as_mut()
            .ok_or_else(|| fault("normalizer_protocol_error"))?;
        let write = async {
            stdin.write_all(input).await?;
            stdin.write_all(b"\n").await?;
            stdin.flush().await
        };
        let read = async {
            let mut output = Vec::new();
            BufReader::new(stdout.take((LIMIT + 2) as u64))
                .read_until(b'\n', &mut output)
                .await
                .map_err(|_| fault("normalizer_protocol_error"))?;
            if output.len() > LIMIT + 1 {
                return Err(fault("normalizer_output_limit"));
            }
            Ok(output)
        };
        let (output, written) = tokio::try_join!(read, async { Ok(write.await) })?;
        if !output.ends_with(b"\n") {
            match child
                .wait()
                .await
                .map_err(|_| fault("normalizer_exit_failure"))?
                .code()
            {
                Some(2) => {
                    return Err(AppError::invalid(
                        "invalid_source_record",
                        "Invalid source record",
                    ))
                }
                Some(3) => {
                    return Err(AppError::invalid(
                        "unsupported_profile",
                        "Unsupported source profile",
                    ))
                }
                Some(4) => return Err(fault("normalizer_import_failure")),
                _ => return Err(fault("normalizer_exit_failure")),
            }
        }
        written.map_err(|_| fault("normalizer_protocol_error"))?;
        let value: Value =
            serde_json::from_slice(&output).map_err(|_| fault("normalizer_invalid_json"))?;
        if value["schema_version"] != "soorin.ingestion-preview.v1"
            || value["persistent_writes"] != false
        {
            return Err(fault("normalizer_protocol_error"));
        }
        super::soc_ingestion::validate(&value["canonical_event"])
            .map_err(|_| fault("canonical_event_validation_failure"))?;
        *slot = Some(child);
        Ok(value)
    })
    .await
    .map_err(|_| AppError::Conflict("soc_normalizer_timeout".into()))?
}

pub async fn preview(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    raw: Bytes,
) -> ApiResult<Json<Value>> {
    let mut result = normalize(&state, id, &headers, raw.clone()).await?;
    if headers.get("x-soorin-ner-review").is_some_and(|v| v == "1") {
        ner::review(&state, id, &raw, &mut result).await;
    }
    if headers
        .get("x-soorin-receipt-lookup")
        .is_some_and(|h| h == "1")
    {
        let event = &result["canonical_event"];
        let key = super::soc_ingestion::source_key(event)?;
        let checksum = event["content_checksum"]
            .as_str()
            .ok_or_else(|| fault("normalizer_protocol_error"))?;
        let rows: Vec<(Uuid, bool)> = sqlx::query_as(
            "SELECT id, (checksum=$3 AND acceptance_run IS NULL) AS exact FROM soorin_ingestion_receipts
             WHERE source_id=$1 AND source_key=$2 ORDER BY exact DESC LIMIT 1"
        ).bind(id).bind(key).bind(checksum).fetch_all(&state.pool).await?;
        result["receipt_lookup"] = match rows.first() {
            None => json!({"state":"absent"}),
            Some((receipt, true)) => {
                let version =
                    super::soc_ingestion::current_bound_version(&state.pool, id, *receipt, event)
                        .await
                        .map_err(|_| fault("receipt_verification_failed"))?;
                json!({"state":"accepted","receipt_id":receipt,
                       "current_bound_document_version":version,"content_checksum":checksum})
            }
            Some(_) => json!({"state":"conflict"}),
        };
    }
    result["supports_acceptance_run"] = json!(true);
    Ok(Json(result))
}

pub async fn ingest(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    raw: Bytes,
) -> ApiResult<Json<Value>> {
    let started = std::time::Instant::now();
    let normalized = normalize(&state, id, &headers, raw).await?;
    tracing::debug!(source_id=%id, duration_ms=started.elapsed().as_millis(), "soc.normalized");
    super::soc_ingestion::admit_curated(state, id, headers, normalized["canonical_event"].clone())
        .await
}

#[cfg(test)]
mod adapter_process_tests {
    use super::*;
    #[tokio::test]
    async fn python_preview_admits_fractional_confidence_and_unicode() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut command = tokio::process::Command::new("python3");
        command
            .args(["-S", "-m", "soorin.ops.http_adapter", "--worker"])
            .env("PYTHONPATH", root)
            .env("PYTHONDONTWRITEBYTECODE", "1");
        // Preserve the exact Python spelling all the way through stdin.
        let public = r#"{"profile":"agentic-soc.triage-result.v1","record":{"decision_id":"00000000-0000-0000-0000-000000000001","alert_row_id":"00000000-0000-0000-0000-000000000002","investigation_run_id":"00000000-0000-0000-0000-000000000003","agent_id":"auto_triage:memory","decision_source":"memory","confidence":0.36995516654807925,"confidence_semantics":"soc_reported_score_0_1","verdict":"needs_review","decided_at":"2026-01-01T00:00:00Z"}}"#;
        let transport = json!({"http_body":public,"scope":{"tenant_id":"synthetic","source_system":"splunk","source_instance":"synthétique"}});
        let preview = run_adapter(
            &mut None,
            command,
            &serde_json::to_vec(&transport).unwrap(),
            std::time::Duration::from_secs(5),
        )
        .await
        .unwrap();
        assert_eq!(preview["persistent_writes"], false);
    }

    #[tokio::test]
    async fn failures_are_bounded_and_do_not_echo_records() {
        for (program, expected) in [
            ("import sys; sys.exit(1)", "normalizer_exit_failure"),
            ("import sys; sys.exit(4)", "normalizer_import_failure"),
            ("print('synthetic-private')", "normalizer_invalid_json"),
            ("print('{}')", "normalizer_protocol_error"),
            ("print('x' * 1100000)", "normalizer_output_limit"),
        ] {
            let mut command = tokio::process::Command::new("python3");
            command.args(["-S", "-c", program]);
            let error = run_adapter(&mut None, command, b"{}", std::time::Duration::from_secs(3))
                .await
                .unwrap_err();
            assert!(error.to_string().contains(expected));
        }
        let mut command = tokio::process::Command::new("python3");
        command.args(["-S", "-c", "import time; time.sleep(2)"]);
        assert!(matches!(
            run_adapter(
                &mut None,
                command,
                b"{}",
                std::time::Duration::from_millis(30)
            )
            .await,
            Err(AppError::Conflict(_))
        ));
    }
}
