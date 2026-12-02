import unittest

from soorin.evaluation.graph_quality_datasets import evaluate


class GraphQualityDatasetsTests(unittest.TestCase):
    def test_role_ground_truth_schema_diversity_and_shared_ip_hub(self):
        for label, count in (("A", 20), ("B", 100), ("C", 250)):
            with self.subTest(dataset=label):
                report = evaluate(label)
                self.assertEqual(report["records"], count)
                self.assertTrue(report["passed"], report)
        self.assertEqual(report["hub_distinct_alerts"], 250)
        self.assertEqual(report["hub_distinct_addresses"], 1)
