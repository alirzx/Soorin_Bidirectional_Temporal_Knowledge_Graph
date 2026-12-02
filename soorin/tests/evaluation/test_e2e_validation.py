from __future__ import annotations

import argparse
import json
import unittest

from soorin.e2e.local_validation import DEFAULT_FIXTURE, _graph_assertions, build_report, select_isolated_api


class E2EValidationTests(unittest.TestCase):
    def test_open_edge_wording_is_not_typed_materialization(self):
        check = _graph_assertions({"nodes": [], "edges": [
            {"predicate": "observed_on", "inferred": True, "label": "observed on"},
        ]})
        self.assertEqual(check.status, "FAIL")
        self.assertIn("observed_on", check.evidence["missing_relations"])

    def test_only_isolated_loopback_api_is_allowed(self):
        self.assertEqual(select_isolated_api("http://127.0.0.1:2516"), "http://127.0.0.1:2516")
        for url in (
            "http://127.0.0.1:1516", "http://localhost:9999", "http://example.test:2516",
            "https://127.0.0.1:2516", "http://user:secret@127.0.0.1:2516",
        ):
            with self.subTest(url=url), self.assertRaises(ValueError):
                select_isolated_api(url)

    def test_fixture_qualified_user_survives_normalization_and_statements(self):
        from soorin.adapters.splunk import normalize_llm_payload
        from soorin.adapters.utopia.statements_adapter import StatementsAdapter

        row = json.loads(DEFAULT_FIXTURE.read_text())["records"][0]
        event = normalize_llm_payload(
            row["llm_payload"], raw_record=row["raw_record"],
            tenant_id=row["tenant_id"], source_instance=row["source_instance"],
        ).event
        user, = [item for item in event.entities if item.entity_type == "UserAccount"]
        self.assertEqual(user.normalized_value, "e2e\\analyst")
        link, = [item for item in event.relations if item.relation_type == "INVOLVES_USER"]
        self.assertEqual(link.object_entity_id, user.entity_id)
        self.assertEqual(link.confidence_category, "asserted")
        fields = {item.evidence_id: item.field_path for item in event.evidence}
        self.assertEqual([fields[eid] for eid in link.evidence_ids], ["llm_payload.alert_fields.user"])
        published = StatementsAdapter().render(event)
        self.assertIn([user.entity_id, "UserAccount", True], published["e"])
        statement, = [item for item in published["s"] if item[2] == "involves user"]
        self.assertEqual(statement[3], user.entity_id)
        self.assertEqual(json.loads(statement[5]["evidence_ids"]), list(link.evidence_ids))
        manifests = [json.loads(item[4]) for item in published["s"] if item[2] == "has evidence metadata"]
        self.assertTrue(any(
            item["evidence_id"] in link.evidence_ids and item["field_path"] == "llm_payload.alert_fields.user"
            for item in manifests
        ))

    def test_offline_report_is_machine_readable_and_truthful(self):
        args = argparse.Namespace(
            fixture=DEFAULT_FIXTURE,
            base_url="http://127.0.0.1:2516",
            execute=False,
            semantic_enabled=False,
            timeout=1.0,
            poll_seconds=0.0,
            report=None,
        )
        report, exit_code = build_report(args)
        self.assertEqual(exit_code, 0)
        self.assertEqual(report["schema_version"], "soorin.soc.e2e-report.v1")
        self.assertTrue(report["synthetic"])
        statuses = {item["name"]: item["status"] for item in report["checks"]}
        self.assertEqual(statuses["normalize_and_render"], "PASS")
        self.assertEqual(statuses["required_entity_coverage"], "PASS")
        self.assertEqual(statuses["statements_push"], "NOT RUN")
        self.assertEqual(statuses["persistent_identity_conflict"], "BLOCKED")


if __name__ == "__main__":
    unittest.main()
