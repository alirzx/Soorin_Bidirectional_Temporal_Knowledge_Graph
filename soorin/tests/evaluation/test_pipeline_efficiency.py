"""Offline contract checks. Actual model benchmarks are separate opt-in runs."""
import unittest

from soorin.ops.efficiency_ranking import metrics
from soorin.ops.pipeline_corpus import generate
from soorin.ops.http_adapter import normalize


class PipelineCorpusTests(unittest.TestCase):
    def test_exact_native_scope_and_evidence(self):
        rows = list(generate(48))
        self.assertEqual(rows, list(generate(48)))
        self.assertEqual({0, 1}, {row["scope"] for row in rows})
        keys = {row["expect"]["alert"] for row in rows}
        self.assertEqual(len(keys), 48)
        self.assertTrue(keys.isdisjoint(row["expect"]["alert"] for row in generate(48,held_out=True)))
        for row in rows:
            expected = row["expect"]
            event = normalize(dict(**row["body"],tenant_id="tenant-blue",source_system="splunk",
                                   source_instance="splunk-e2e"))["canonical_event"]
            self.assertEqual(expected["alert"],event["source_record_id"])
            evidence = {e["evidence_id"] for e in event["evidence"]}
            self.assertIn(expected["evidence"],evidence)
            entities = {e["entity_id"]:e["normalized_value"] for e in event["entities"]}
            for role, collection, column, predicate in [
                ("source","relations","relation_type","ORIGINATED_FROM"),
                ("destination","facts","predicate","destination address")
            ]:
                found = [e for e in event.get(collection,[]) if e[column] == predicate]
                self.assertEqual({entities[e["object_entity_id"]] for e in found},
                                 {expected[role]} if expected[role] else set())
                for observation in found:
                    self.assertTrue(observation["evidence_ids"])
                    self.assertTrue(set(observation["evidence_ids"]) <= evidence)

    def test_cutoff_metrics(self):
        result = metrics([1, 2, 5], 4)
        self.assertAlmostEqual(result["recall"], 2/3)
        self.assertAlmostEqual(result["precision"], 1/6)
        self.assertAlmostEqual(result["mrr"], 0.5)
