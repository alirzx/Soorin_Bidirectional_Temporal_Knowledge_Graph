"""Hermetic coverage of the curated receiver and existing native admission contract."""

import unittest
from uuid import UUID

from soorin.adapters.soc_derived import CASE_PROFILE, TRIAGE_PROFILE
from soorin.contracts.triage_decision import VERDICTS
from soorin.ops.http_adapter import PROFILE, normalize

ALERT = str(UUID(int=1))
CASE = str(UUID(int=2))
DECISION = str(UUID(int=3))
RUN = str(UUID(int=4))
REVISION = str(UUID(int=5))
WHEN = "2026-11-30T10:00:00Z"


def event(profile, record, *, tenant="blue", system="splunk", instance="fixture"):
    preview = normalize(dict(profile=profile, record=record, tenant_id=tenant, source_system=system,
                             source_instance=instance))
    assert preview["persistent_writes"] is False
    return preview["canonical_event"]


def triage(**values):
    return dict(dict(decision_id=DECISION, alert_row_id=ALERT, investigation_run_id=RUN, agent_id="auto_triage:memory",
        verdict="needs_review", confidence=0, confidence_semantics="soc_reported_score_0_1",
        decided_at=WHEN, decision_source="memory"), **values)


def case(**values):
    return dict(dict(case_id=CASE, revision_id=REVISION, observed_at=WHEN, created_at=WHEN,
        part=0, part_count=1, alert_count=1, binding_alert_count=1, member_alert_ids=[ALERT],
        title="Synthetic case", status="new"), **values)


class DerivedContractTests(unittest.TestCase):
    def test_all_classifications_and_review_provenance_are_distinct(self):
        for verdict in VERDICTS:
            with self.subTest(verdict=verdict):
                output = event(TRIAGE_PROFILE, triage(verdict=verdict, rationale="credential must not be retained"))
                facts = {fact["predicate"]: fact["object_value"] for fact in output["facts"]}
                self.assertEqual(facts["SOC_verdict"], verdict)
                self.assertEqual(facts["SOC_confidence"], 0)
                self.assertNotIn("SOC_model_version", facts)
                self.assertNotIn("SOC_review_status", facts)
                self.assertNotIn("SOC_rationale", facts)
                self.assertTrue(all(fact["confidence_category"] == "asserted" and fact["evidence_ids"]
                                    for fact in output["facts"]))

    def test_non_model_provenance_and_legacy_prose_are_minimized(self):
        output = event(TRIAGE_PROFILE, triage(tier="cached", decision_source="cached",
                       model_version="unverified-model", rationale="Unrestricted fixture rationale",
                       findings=["Unrestricted fixture finding"]))
        facts = {fact["predicate"]: fact["object_value"] for fact in output["facts"]}
        self.assertEqual(facts["SOC_decision_source"], "cached")
        self.assertEqual(facts["SOC_tier"], "cached")
        self.assertNotIn("SOC_model_version", facts)
        self.assertNotIn("SOC_rationale", facts)
        self.assertNotIn("SOC_findings", facts)
        output = event(TRIAGE_PROFILE, triage(tier="llm", decision_source="llm", model_version="fixture-model"))
        self.assertTrue(any(row["predicate"] == "SOC_model_version" for row in output["facts"]))

    def test_case_parts_require_expected_membership_and_expose_revision_identity(self):
        with self.assertRaisesRegex(ValueError, "incomplete_case_part"):
            event(CASE_PROFILE, case(member_alert_ids=[], binding_alert_count=1))
        with self.assertRaisesRegex(ValueError, "incomplete_case_part"):
            event(CASE_PROFILE, case(alert_count=65, binding_alert_count=65, part_count=1))
        output = event(CASE_PROFILE, case(summary="Unrestricted fixture description"))
        facts = {fact["predicate"]: fact["object_value"] for fact in output["facts"]}
        self.assertEqual(facts["SOC_case_revision_id"], REVISION)
        self.assertNotIn("SOC_summary", facts)

    def test_scope_unknown_values_and_nonfinite_confidence_are_rejected(self):
        for kwargs in ({"verdict": "likely_tp"}, {"confidence": float("nan")}, {"confidence": True},
                       {"tenant_id": "outside"}):
            with self.subTest(kwargs=kwargs), self.assertRaises(ValueError):
                event(TRIAGE_PROFILE, triage(**kwargs))
        with self.assertRaises(ValueError):
            event(CASE_PROFILE, case(), system="external")

    def test_alert_authority_is_identical_in_all_profiles(self):
        original = event(PROFILE, {"alert_row_id": ALERT, "event_time": WHEN, "title": "fixture"})
        decision = event(TRIAGE_PROFILE, triage())
        membership = event(CASE_PROFILE, case())
        for other in (decision, membership):
            self.assertEqual(next(row["entity_id"] for row in original["entities"] if row["entity_type"] == "SecurityAlert"),
                             next(row["entity_id"] for row in other["entities"] if row["entity_type"] == "SecurityAlert"))
        self.assertEqual(decision["relations"][0]["relation_type"], "HAS_DECISION")
        self.assertEqual(membership["relations"][0]["relation_type"], "PART_OF_CASE")
        self.assertEqual(membership["source_record_id"], CASE + ":0")

    def test_ordered_case_chunks_share_identity_and_allow_empty_tail_revision(self):
        baseline = event(CASE_PROFILE, case(part_count=2))
        later = event(CASE_PROFILE, case(part=1, part_count=2, member_alert_ids=[], revision_id=str(UUID(int=6)),
                                         observed_at="2026-12-01T00:00:00Z"))
        self.assertEqual(next(row["entity_id"] for row in baseline["entities"] if row["entity_type"] == "SOCCase"),
                         later["entities"][0]["entity_id"])
        self.assertNotEqual(baseline["source_record_id"], later["source_record_id"])
        self.assertEqual(later["relations"], [])
        self.assertEqual(event(CASE_PROFILE, case()), event(CASE_PROFILE, case()))
        self.assertNotEqual(event(CASE_PROFILE, case(), tenant="foreign")["content_checksum"],
                            event(CASE_PROFILE, case())["content_checksum"])
        with self.assertRaises(ValueError):
            event(CASE_PROFILE, case(member_alert_ids=[str(UUID(int=i)) for i in range(65)]))
