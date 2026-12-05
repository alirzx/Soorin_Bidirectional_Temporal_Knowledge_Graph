"""Exercise the actual isolated adapter process without network or persistence."""
import json
import subprocess
import sys
from uuid import UUID


def main():
    key = str(UUID(int=1))
    when = "2026-01-01T00:00:00Z"
    cases = [
        ("agentic-soc.splunk-curated.v1", {"alert_row_id": key, "event_time": when, "host": "synthetic.example"}, "security_alert"),
        ("agentic-soc.triage-result.v1", {"decision_id": key, "alert_row_id": key, "investigation_run_id": key,
         "agent_id": "auto_triage:memory", "verdict": "needs_review", "confidence": 0.36995516654807925,
         "confidence_semantics": "soc_reported_score_0_1", "decided_at": when, "decision_source": "memory"}, "triage_decision"),
        ("agentic-soc.case-record.v1", {"case_id": key, "revision_id": key, "observed_at": when, "created_at": when,
         "part": 0, "part_count": 1, "alert_count": 1, "binding_alert_count": 1, "member_alert_ids": [key]}, "soc_case"),
    ]
    for profile, record, kind in cases:
        wire = {"scope": {"tenant_id": "synthetic", "source_system": "splunk", "source_instance": "smoke"},
                "http_body": json.dumps({"profile": profile, "record": record})}
        proc = subprocess.run([sys.executable, "-S", "-m", "soorin.ops.http_adapter"],
                              input=json.dumps(wire).encode(), stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL, timeout=10)
        if proc.returncode:
            raise SystemExit(f"{kind} normalizer smoke failed (exit {proc.returncode})")
        result = json.loads(proc.stdout)
        if result.get("persistent_writes") is not False or result["canonical_event"]["event_type"] != kind:
            raise SystemExit(f"{kind} normalizer smoke contract failed")
    print("Three synthetic normalizer previews passed")


if __name__ == "__main__":
    main()
