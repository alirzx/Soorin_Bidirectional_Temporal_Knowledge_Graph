//! Explicit preview only. Never called by ingestion or receipt replay.
use crate::state::AppState;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

const MODEL: &str = "bnsapa/cybersecurity-ner@1ad52f1a7686a58da2a427c0706d8b868df47181";
#[cfg(not(test))]
const BASE: &str = "http://models:8082";
// The isolated native test binary uses a loopback-only model worker.
// Both the explicit grant and trusted-origin checks remain mandatory.
#[cfg(test)]
const BASE: &str = "http://127.0.0.1:58462";
static CAPACITY: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

fn grants() -> anyhow::Result<Vec<[Uuid; 3]>> {
    match std::env::var("SOORIN_SOC_NER_PREVIEW_SCOPES") {
        Err(std::env::VarError::NotPresent) => Ok(Vec::new()),
        value => Ok(serde_json::from_str(&value?)?),
    }
}
pub(crate) fn check_config() -> anyhow::Result<()> {
    grants().map(|_| ())
}

fn eligible(raw: &[u8]) -> Option<String> {
    let body: Value = serde_json::from_slice(raw).ok()?;
    if body["profile"] != "agentic-soc.splunk-curated.v1" {
        return None;
    }
    ["message", "description", "summary"]
        .into_iter()
        .filter_map(|k| body["record"][k].as_str())
        .map(str::trim)
        .find(|s| {
            s.is_ascii()
                && (16..=384).contains(&s.len())
                && s.split_ascii_whitespace().count() >= 3
                && !s.chars().any(char::is_control)
        })
        .map(String::from)
}

fn candidates(event: &Value, text: &str, response: &Value) -> Option<Vec<Value>> {
    if response["model"] != MODEL || response["review_required"] != true {
        return None;
    }
    let mut known = HashSet::new();
    for entity in event["entities"].as_array()? {
        for name in std::iter::once(&entity["normalized_value"])
            .chain(entity["aliases"].as_array().into_iter().flatten())
        {
            known.insert(name.as_str()?.trim().to_lowercase());
        }
    }
    let rows = response["proposals"].as_array()?;
    if rows.len() > 32 {
        return None;
    }
    let mut out = BTreeMap::<String, Value>::new();
    for row in rows {
        let value = row["value"].as_str()?;
        let label = row["source_label"].as_str()?;
        let score = row["score"].as_f64()?;
        if row["entity_type"] != "Indicator"
            || row["model_version"] != MODEL
            || row["review_required"] != true
            || !matches!(label, "INDICATOR" | "MALWARE" | "VULNERABILITY")
            || !(0.8..=1.).contains(&score)
            || value.is_empty()
            || value.len() > 128
            || value.trim() != value
        {
            return None;
        }
        // The pinned service supplies values, not offsets. Resolve whole
        // occurrences locally. Never attribute a repeated value to one span
        // without proof, or a token fragment to a longer identifier.
        let boundary = |c: char| !c.is_alphanumeric() && !matches!(c, '_' | '-');
        let mut spans = text.match_indices(value).filter_map(|(start, _)| {
            let end = start + value.len();
            (text[..start].chars().next_back().is_none_or(boundary)
                && text[end..].chars().next().is_none_or(boundary))
            .then_some((start, end))
        });
        let (start, end) = spans.next()?;
        let span = match (row.get("start"), row.get("end")) {
            (None, None) if spans.next().is_none() => json!([start, end]),
            (None, None) => Value::Null,
            (Some(a), Some(b)) => {
                let (a, b) = (
                    usize::try_from(a.as_u64()?).ok()?,
                    usize::try_from(b.as_u64()?).ok()?,
                );
                if (a, b) != (start, end) && !spans.any(|pair| pair == (a, b)) {
                    return None;
                }
                json!([a, b])
            }
            _ => return None,
        };
        let key = value.to_ascii_lowercase();
        if known.contains(&key)
            || out
                .get(&key)
                .is_some_and(|x| x["score"].as_f64().unwrap_or_default() >= score)
        {
            continue;
        }
        out.insert(
            key,
            json!({"entity_type":"Indicator","value":value,"score":score,"source_label":label,
            "model_version":MODEL,"review_required":true,"provenance":"model_proposed","span_bytes":span}),
        );
    }
    let mut ranked: Vec<_> = out.into_values().collect();
    ranked.sort_by(|a, b| {
        b["score"]
            .as_f64()
            .unwrap()
            .total_cmp(&a["score"].as_f64().unwrap())
    });
    ranked.truncate(8);
    Some(ranked)
}

pub(super) async fn review(state: &AppState, source: Uuid, raw: &[u8], preview: &mut Value) {
    preview["ner_status"] = json!("not_authorized");
    let Ok(scopes) = grants() else { return };
    let Some(kb) = preview["knowledge_base_id"]
        .as_str()
        .and_then(|v| v.parse::<Uuid>().ok())
    else {
        return;
    };
    let Ok(k) = utopia_store::kbs::get(&state.pool, kb).await else {
        return;
    };
    let origins = std::env::var("UTOPIA_MODEL_TRUSTED_ORIGINS").unwrap_or_default();
    review_scoped(
        [k.workspace_id, kb, source],
        &scopes,
        raw,
        preview,
        BASE,
        &origins,
    )
    .await;
}

async fn review_scoped(
    scope: [Uuid; 3],
    scopes: &[[Uuid; 3]],
    raw: &[u8],
    preview: &mut Value,
    base: &str,
    origins: &str,
) {
    preview["ner_status"] = json!("not_authorized");
    if !scopes.contains(&scope) {
        return;
    }
    preview["ner_status"] = json!("ineligible");
    let Some(text) = eligible(raw) else { return };
    preview["ner_status"] = json!("unavailable");
    if !utopia_llm::egress::trusted(base, origins) {
        return;
    }
    let Ok(_permit) = CAPACITY.try_acquire() else {
        preview["ner_status"] = json!("busy");
        return;
    };
    let client =
        utopia_llm::LlmClient::new(base, None, MODEL).with_gateway_from_env(&scope[0].to_string());
    let Ok(Ok(response)) =
        tokio::time::timeout(std::time::Duration::from_secs(3), client.review_ner(&text)).await
    else {
        return;
    };
    let Some(rows) = candidates(&preview["canonical_event"], &text, &response) else {
        preview["ner_status"] = json!("invalid_response");
        return;
    };
    preview["ner_status"] = json!(if rows.is_empty() {
        "no_candidates"
    } else {
        "review_only"
    });
    preview["ner_proposals"] = json!(rows);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn scoped_review_is_explicit_and_never_mutates_evidence() {
        let server = wiremock::MockServer::start().await;
        let base = server.uri();
        let scope = [Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7()];
        let body=json!({"profile":"agentic-soc.splunk-curated.v1","record":{"message":"Example malware was observed"}}).to_string();
        let mut result = json!({"canonical_event":{"entities":[]},"ner_proposals":[]});
        for i in 0..3 {
            let mut other = scope;
            other[i] = Uuid::now_v7();
            review_scoped(scope, &[other], body.as_bytes(), &mut result, &base, &base).await;
            assert_eq!(result["ner_status"], "not_authorized");
        }
        review_scoped(scope, &[scope], body.as_bytes(), &mut result, &base, "").await;
        assert_eq!(result["ner_status"], "unavailable");
        assert!(server.received_requests().await.unwrap().is_empty());
        review_scoped(scope, &[scope], body.as_bytes(), &mut result, &base, &base).await;
        assert_eq!(result["ner_status"], "unavailable");
        wiremock::Mock::given(wiremock::matchers::path("/ner"))
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(
                json!({"model":MODEL,"review_required":true,
                "proposals":[{"model_version":MODEL,"source_label":"MALWARE","review_required":true,
                "value":"malware","score":0.95,"entity_type":"Indicator"}]}),
            ))
            .mount(&server)
            .await;
        review_scoped(scope, &[scope], body.as_bytes(), &mut result, &base, &base).await;
        assert_eq!(result["ner_status"], "review_only");
        assert_eq!(result["canonical_event"], json!({"entities":[]}));
        assert_eq!(result["ner_proposals"][0]["provenance"], "model_proposed");
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }

    #[test]
    fn only_eligible_prose_and_reviewed_spans() {
        let text = "Synthetic Malware on host was reported";
        let record = |s: &str| {
            json!({"profile":"agentic-soc.splunk-curated.v1","record":{"message":s}}).to_string()
        };
        assert_eq!(eligible(record(text).as_bytes()).as_deref(), Some(text));
        for s in ["short", "گزارش رویداد آزمایشی", &"word ".repeat(100)] {
            assert!(eligible(record(s).as_bytes()).is_none())
        }
        let event = json!({"entities":[{"normalized_value":"HOST"}]});
        let row = |v: &str| json!({"model_version":MODEL,"review_required":true,"entity_type":"Indicator","score":0.93,"value":v,"source_label":"MALWARE"});
        let mut reply = json!({"model":MODEL,"review_required":true,"proposals":[row("Malware"),row("Malware"),row("host")]});
        assert_eq!(candidates(&event, text, &reply).unwrap().len(), 1);
        assert_eq!(
            candidates(&event, text, &reply).unwrap()[0]["span_bytes"],
            json!([10, 17])
        );
        assert!(candidates(&event, "Synthetic AntiMalware on host", &reply).is_none());
        assert_eq!(
            candidates(&event, "Malware Malware host", &reply).unwrap()[0]["span_bytes"],
            Value::Null
        );
        reply["proposals"][0]["start"] = json!(0);
        reply["proposals"][0]["end"] = json!(7);
        assert!(candidates(&event, text, &reply).is_none());
        reply["proposals"][0] = row("Malware");
        reply["proposals"][0]["entity_type"] = json!("Host");
        assert!(candidates(&event, text, &reply).is_none());
    }
}
