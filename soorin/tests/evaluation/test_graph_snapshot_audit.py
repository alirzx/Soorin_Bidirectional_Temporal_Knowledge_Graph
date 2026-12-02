import json
import unittest
from uuid import UUID

from soorin.evaluation.graph_snapshot_audit import SCHEMA, audit

KB, OTHER, ALERT, IP, FACT, RECEIPT = (str(UUID(int=i)) for i in range(1, 7))


class GraphSnapshotAuditTests(unittest.TestCase):
    def test_detects_role_scope_duplicate_and_receipt_defects_without_echoing_content(self):
        alert = {"id": ALERT, "kb_id": KB, "type": "security_alert", "name": "soorin:securityalert:" + "a" * 64}
        ip = {"id": IP, "kb_id": KB, "type": "ip_address", "provisional": True,
              "source_namespaces": ["private-fixture-a", "private-fixture-b"]}
        fact = {"id": FACT, "kb_id": KB, "subject_id": ALERT, "object_id": IP,
                "predicate": "originated_from", "evidence_ids": ["secret-evidence-id"]}
        snapshot = {
            "schema_version": SCHEMA, "kb_id": KB,
            "complete": dict(names=True, facts=True, evidence=True, entities=True, identity=True),
            "entities": [alert, ip, dict(ip, kb_id=OTHER)],
            "facts": [fact, fact],
            "evidence": [{"kb_id": KB, "id": "secret-evidence-id", "field_path": "llm_payload.description"}],
            "receipts": [{"id": RECEIPT, "kb_id": KB, "status": "bound",
                          "expected_checksum": "a" * 64, "version_checksum": "b" * 64}],
        }
        run = audit(snapshot, kb_id=KB, hub_threshold=1, include_ids=True)
        for key in ("internal_display_name", "ambiguous_network_scope", "cross_source_provisional",
                    "duplicate_fact", "cross_kb", "missing_alert_title", "receipt_document_version"):
            self.assertEqual(run["findings"][key], 1, key)
        self.assertEqual(run["findings"]["unsupported_direction"], 2)
        self.assertEqual(run["findings"]["high_degree"], 2)
        self.assertEqual(run["investigation_ids"]["unsupported_direction"], [FACT])
        serialized = json.dumps(run)
        for sensitive in ("secret-evidence-id", "private-fixture-a", "a" * 64):
            self.assertNotIn(sensitive, serialized)

    def test_partial_snapshot_does_not_infer_missing_history_or_aliases(self):
        snapshot = {"schema_version": SCHEMA, "kb_id": KB,
                    "entities": [{"id": ALERT, "kb_id": KB, "type": "security_alert"}],
                    "receipts": [{"id": RECEIPT, "kb_id": KB, "status": "bound",
                                  "expected_checksum": "a" * 64, "version_checksum": "a" * 64,
                                  "latest_checksum": "b" * 64}]}
        report = audit(snapshot, kb_id=KB)
        self.assertFalse(any(report["findings"].values()))
        self.assertEqual(report["insufficient_evidence"]["unlinked_entity"], 1)
        self.assertEqual(report["insufficient_evidence"]["missing_alert_title"], 1)
        self.assertEqual(report["investigation_ids"], {})
        with self.assertRaisesRegex(ValueError, "invalid_snapshot_scope"):
            audit(snapshot, kb_id=OTHER)
