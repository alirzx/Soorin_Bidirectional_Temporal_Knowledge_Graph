"""Convert attributed SOC decisions and committed Case snapshots to native events."""

import hashlib
import re
from uuid import UUID

from soorin.contracts.knowledge_event_v1 import (
    CanonicalEntity, EvidenceReference, KnowledgeRelation, SecurityKnowledgeEvent,
    TemporalFact, canonical_json, normalize_timestamp,
)
from soorin.contracts.native_profile import validate_native_event
from soorin.contracts.triage_decision import TriageDecision
from soorin.identity.canonical_keys import IdentityInput, resolve_identity

TRIAGE_PROFILE = "agentic-soc.triage-result.v1"
CASE_PROFILE = "agentic-soc.case-record.v1"
CASE_PART_LIMIT = 64
_TRIAGE_FIELDS = frozenset({
    "decision_id", "alert_row_id", "investigation_run_id", "agent_id", "verdict", "confidence",
    "confidence_semantics", "decided_at", "model_version", "decision_source", "tier",
    "rationale", "findings", "review_status", "human_override", "revision", "auto_closed",
    "associated_case_id", "supersedes_decision_id", "evidence_ids",
})
_CASE_FIELDS = frozenset({
    "case_id", "case_number", "title", "summary", "severity", "status", "creation_method",
    "created_at", "observed_at", "revision_id", "member_alert_ids", "alert_count",
    "binding_alert_count", "part", "part_count",
})
_CONFIDENTIAL_MARKERS = re.compile(
    r"(?i)\b(?:password|passwd|credentials?|authorization|bearer|secrets?|api[_ -]?key|access[_ -]?token|private key)\b"
)


_TOKEN_SHAPE = re.compile(
    r"gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|(?:AKIA|ASIA)[A-Z0-9]{16}|"
    r"(?:sk-|xox[baprs]-)[A-Za-z0-9_-]{20,}|eyJ[A-Za-z0-9_-]+\.eyJ[A-Za-z0-9_-]+\."
)
_DECISION_SOURCES = frozenset({"llm", "deterministic", "cached", "memory", "override"})


def _uuid(value):
    return str(UUID(value))


def _clean(value, limit=512):
    if not isinstance(value, str):
        raise ValueError("invalid_derived_text")
    if _CONFIDENTIAL_MARKERS.search(value) or _TOKEN_SHAPE.search(value):
        return None
    return " ".join(value.split())[:limit] or None


def _items(values, limit):
    if not isinstance(values, list) or len(values) > limit:
        raise ValueError("derived_list_limit")
    return values


def _integer(value, minimum, maximum):
    if type(value) is not int or not minimum <= value <= maximum:
        raise ValueError("invalid_derived_integer")
    return value


def _hash(value):
    return hashlib.sha256(value.encode()).hexdigest()


def normalize_derived(profile, record, *, tenant_id, source_instance):
    allowed = {TRIAGE_PROFILE: _TRIAGE_FIELDS, CASE_PROFILE: _CASE_FIELDS}.get(profile)
    if allowed is None or any(key not in allowed for key in record):
        raise ValueError("invalid_derived_fields")

    entities = {}
    relations = []

    def entity(kind, key, authority):
        decision = resolve_identity(IdentityInput(tenant_id, "splunk", source_instance, kind, key, key))
        return entities.setdefault(decision.canonical_key, CanonicalEntity(
            decision.canonical_key, kind, decision.normalized_value, source_identifiers={authority: key},
        ))

    if profile == TRIAGE_PROFILE:
        event_type = "triage_decision"
        source_record_id = _uuid(record["decision_id"])
        revision = _integer(record.get("revision", 1), 1, 1_000_000)
        revision_id = str(revision)
        when = normalize_timestamp(record["decided_at"], "decided_at", required=True)
        evidence = tuple(_uuid(item) for item in _items(record.get("evidence_ids", []), 30))
        decision = TriageDecision(
            decision_id=source_record_id, tenant_id=tenant_id, alert_id=_uuid(record["alert_row_id"]),
            investigation_run_id=_uuid(record["investigation_run_id"]), agent_id=record["agent_id"],
            verdict=record["verdict"], confidence=record["confidence"], confidence_semantics=record["confidence_semantics"],
            evidence_ids=evidence, decided_at=when, model_version=record.get("model_version"),
            revision=revision, review_status=record.get("review_status", "pending"), human_override=record.get("human_override"),
        )
        anchor = entity("TriageDecision", source_record_id, "soc_decision_id")
        alert = entity("SecurityAlert", decision.alert_id, "soc_alert_row_id")
        relations.append((alert, "HAS_DECISION", anchor))
        for reference in evidence:
            relations.append((anchor, "SUPPORTED_BY", entity("EvidenceReference", reference, "soc_evidence_id")))
        if case := record.get("associated_case_id"):
            relations.append((anchor, "PART_OF_CASE", entity("SOCCase", _uuid(case), "soc_case_id")))
        if previous := record.get("supersedes_decision_id"):
            if _uuid(previous) == source_record_id:
                raise ValueError("decision_cannot_supersede_itself")
            relations.append((anchor, "SUPERSEDES", entity("TriageDecision", _uuid(previous), "soc_decision_id")))
        metadata = {key: val for key, val in decision.to_dict().items() if key in {
            "verdict", "confidence", "confidence_semantics", "review_status", "human_override",
            "agent_id", "model_version", "investigation_run_id", "revision",
        }}
        if "review_status" not in record:
            metadata.pop("review_status")
        for key in ("agent_id", "confidence_semantics", "model_version"):
            if metadata.get(key) is not None:
                metadata[key] = _clean(metadata[key], 128)
        tier = record.get("tier")
        source = record.get("decision_source")
        if tier is not None:
            metadata["tier"] = _clean(tier, 128)
        # A claimed source must agree with a recorded original tier.
        if isinstance(source, str) and source in _DECISION_SOURCES and (tier is None or tier == source):
            metadata["decision_source"] = source
        if tier != "llm" and not (tier is None and metadata.get("decision_source") == "llm"):
            metadata.pop("model_version", None)
        # Legacy prose fields remain accepted at the envelope boundary. The
        # derived graph stores structured provenance rather than free-form evidence.
        if "findings" in record:
            _items(record["findings"], 8)
        if "auto_closed" in record:
            if type(record["auto_closed"]) is not bool:
                raise ValueError("invalid_auto_closed")
            metadata["auto_closed"] = record["auto_closed"]
    else:
        event_type = "soc_case"
        case_id = _uuid(record["case_id"])
        part = _integer(record["part"], 0, 63)
        part_count = _integer(record["part_count"], 1, 64)
        if part >= part_count:
            raise ValueError("invalid_case_part")
        source_record_id = f"{case_id}:{part}"
        revision_id = _uuid(record["revision_id"])
        when = normalize_timestamp(record["observed_at"], "observed_at", required=True)
        anchor = entity("SOCCase", case_id, "soc_case_id")
        members = [_uuid(item) for item in _items(record["member_alert_ids"], CASE_PART_LIMIT)]
        if len(members) != len(set(members)):
            raise ValueError("duplicate_case_member")
        for member in members:
            relations.append((entity("SecurityAlert", member, "soc_alert_row_id"), "PART_OF_CASE", anchor))
        metadata = {
            "created_at": normalize_timestamp(record["created_at"], "created_at", required=True),
            "alert_count": _integer(record["alert_count"], len(members), 2**31 - 1),
            "part_count": part_count, "part": part,
        }
        metadata["binding_alert_count"] = _integer(record["binding_alert_count"], len(members), min(metadata["alert_count"], 4096))
        binding_count = metadata["binding_alert_count"]
        expected_members = max(0, min(CASE_PART_LIMIT, binding_count - part * CASE_PART_LIMIT))
        if len(members) != expected_members or binding_count > part_count * CASE_PART_LIMIT:
            raise ValueError("incomplete_case_part")
        metadata["case_revision_id"] = revision_id
        for key in ("case_number", "title", "severity", "status", "creation_method"):
            if record.get(key) is not None:
                metadata[key] = _clean(record[key], 256)

    # Each relationship cites the authoritative SOC record. Any cited external
    # evidence identifiers are references and confer no independent verification.
    content = {key: value for key, value in metadata.items() if value is not None}
    provenance = EvidenceReference(
        evidence_id=f"soc:{event_type}:{source_record_id}:{revision_id}",
        source_record_id=source_record_id, observed_at=when, source_revision_id=revision_id,
        source_system="splunk", source_instance=source_instance,
        checksum=_hash(canonical_json({"metadata": content, "relations": [link.entity_id for row in relations for link in (row[0], row[2])]})),
    )
    cites = (provenance.evidence_id,)
    subjects = dict.fromkeys(
        (left.entity_id, predicate, right.entity_id) for left, predicate, right in relations
    )
    edges = tuple(KnowledgeRelation(
        "rel:" + _hash(f"{source}|{predicate}|{target}"),
        predicate, source, target, "asserted", valid_from=when, evidence_ids=cites,
    ) for source, predicate, target in subjects)
    facts = tuple(TemporalFact(
        "fact:" + _hash(f"{anchor.entity_id}|{revision_id}|{part if profile == CASE_PROFILE else 0}|{key}"),
        anchor.entity_id, f"SOC_{key}", when, object_value=value,
        valid_from=when, evidence_ids=cites, confidence_category="asserted",
    ) for key, value in content.items())
    event = SecurityKnowledgeEvent(
        tenant_id=tenant_id, source_system="splunk", source_instance=source_instance,
        source_record_id=source_record_id, event_id=f"soc:{event_type}:{source_record_id}:{revision_id}",
        event_type=event_type, event_time=when, observed_at=when, recorded_at=when,
        entities=tuple(entities.values()), relations=edges, facts=facts, evidence=(provenance,),
        source_revision_id=revision_id, curated_payload_version=profile,
    )
    validate_native_event(event)
    return event
