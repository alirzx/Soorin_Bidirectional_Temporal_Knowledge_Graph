"""Normalize Agentic SOC Splunk ``llm_payload`` into the v1 knowledge event.

Durable SOC alert, Splunk notable, source event/finding, rule, run, case, and
report identifiers remain separate. Display names are aliases, not IDs.
"""

from __future__ import annotations

from dataclasses import dataclass, replace
from datetime import UTC, datetime
import hashlib
import json
import re
from typing import Any, Iterable, Mapping

from soorin.contracts import CanonicalEntity, EvidenceReference, KnowledgeRelation, SecurityKnowledgeEvent, TemporalFact
from soorin.contracts.storage_policy import bounded_source_name, minimize, safe_uri
from soorin.extraction import extract_entities
from soorin.extraction.soc_entities import DESTINATION_ENDPOINT_FIELDS, FIELD_TYPES, SOURCE_ENDPOINT_FIELDS, UNSTRUCTURED_FIELDS
from soorin.identity import IdentityInput, resolve_identity
from soorin.identity.normalization import normalize_text


class NormalizationError(ValueError):
    def __init__(self, code: str, message: str) -> None:
        self.code = code
        super().__init__(f"{code}: {message}")


@dataclass(frozen=True, slots=True)
class SourceRecordClassification:
    primary_type: str
    primary_id: str
    event_type: str
    soc_alert_id: str | None = None
    notable_id: str | None = None
    source_event_ids: tuple[str, ...] = ()
    finding_uid: str | None = None
    rule_id: str | None = None
    investigation_run_id: str | None = None
    case_id: str | None = None
    report_id: str | None = None


@dataclass(frozen=True, slots=True)
class NormalizedSplunkEvent:
    event: SecurityKnowledgeEvent
    verified_source_metadata: Mapping[str, Any]
    reported_observations: Mapping[str, Any]
    inferred_relationships: tuple[Mapping[str, Any], ...]
    analyst_assertions: Mapping[str, Any]
    model_generated_conclusions: tuple[Mapping[str, Any], ...]
    retrieval_hints: Mapping[str, Any]
    warnings: tuple[str, ...] = ()


def _mapping(value: Any, name: str, *, allow_missing: bool = False) -> dict[str, Any]:
    if value in (None, "") and allow_missing:
        return {}
    if isinstance(value, Mapping):
        return dict(value)
    if isinstance(value, str):
        try:
            decoded = json.loads(value)
        except json.JSONDecodeError as exc:
            if allow_missing:
                return {}
            raise NormalizationError("malformed_llm_payload", str(exc)) from exc
        if isinstance(decoded, Mapping):
            return dict(decoded)
    raise NormalizationError("invalid_llm_payload_type", f"{name} must be a JSON object or encoded object")


def _now() -> str:
    return datetime.now(UTC).isoformat().replace("+00:00", "Z")


def _first(mapping: Mapping[str, Any], *keys: str) -> str | None:
    for key in keys:
        value = mapping.get(key)
        if value not in (None, "") and not isinstance(value, (Mapping, list, tuple, set, bool)):
            return str(value).strip()
    return None


def _strings(value: Any) -> Iterable[str]:
    if isinstance(value, (list, tuple, set)):
        for item in value:
            yield from _strings(item)
    elif value not in (None, "") and not isinstance(value, (Mapping, bool)):
        yield str(value).strip()


def _unwrap_record(record: Mapping[str, Any] | None, *, tenant_id: str, source_instance: str) -> dict[str, Any]:
    if not isinstance(record, Mapping):
        return {}
    def check_scope(node):
        for key, expected in [('tenant_id', tenant_id), ('source_instance', source_instance), ('source_system', 'splunk')]:
            if key in node and node[key] != expected:
                raise NormalizationError('source_scope_mismatch', 'source envelope conflicts with bound scope')
    outer = dict(record)
    check_scope(outer)
    current = dict(outer)
    alert = outer.get("alert")
    if isinstance(alert, Mapping):
        check_scope(alert)
        current = {**alert, **current}
        durable_id = _first(outer, "alert_row_id", "soc_alert_id", "id") or _first(alert, "alert_row_id", "soc_alert_id", "id")
        if durable_id:
            current["alert_row_id"] = durable_id
    def unwrap(node: Mapping[str, Any], depth: int = 0) -> dict[str, Any]:
        check_scope(node)
        if depth > 8:
            raise NormalizationError("envelope_nesting_limit", "source envelope is too deeply nested")
        result: dict[str, Any] = {}
        for key in ("raw_alert", "raw_event", "ocsf_event", "raw_data", "data"):
            nested = node.get(key)
            if key == "raw_data" and isinstance(nested, str):
                from soorin.contracts.json_input import load_object
                try:
                    nested = load_object(nested)
                except ValueError as exc:
                    raise NormalizationError("invalid_raw_data", "raw_data must contain a bounded JSON object") from exc
            if isinstance(nested, Mapping):
                result.update(unwrap(nested, depth + 1))
        return {**result, **node}
    current = unwrap(current)
    return current


def _nested_first(mapping: Mapping[str, Any], container: str, *keys: str) -> str | None:
    nested = mapping.get(container)
    return _first(nested, *keys) if isinstance(nested, Mapping) else None


def classify_source_record(raw: Mapping[str, Any], payload: Mapping[str, Any]) -> SourceRecordClassification:
    soc_alert_id = _first(raw, "alert_row_id", "soc_alert_id")
    # Agentic_SOC main's API enrichment builder now emits alert.id here. The
    # legacy curated Splunk payload used alert_id for the notable. Only the
    # explicit producer marker selects the newer contract; never guess from UUID shape.
    meta = payload.get("_meta")
    api_enriched = isinstance(meta, Mapping) and meta.get("mode") == "enriched_from_api"
    payload_alert = _first(payload, "alert_id")
    if api_enriched:
        if soc_alert_id and payload_alert and soc_alert_id != payload_alert:
            raise NormalizationError("conflicting_soc_alert_identity", "envelope and API enrichment alert IDs disagree")
        soc_alert_id = soc_alert_id or payload_alert
    notable_id = _first(raw, "notable_id", "source_guid") or (None if api_enriched else payload_alert)
    finding_uid = _nested_first(raw, "finding", "uid", "id")
    source_events: list[str] = []
    for key in ("source_event_ids", "source_event_id", "event_id"):
        source_events.extend(_strings(raw.get(key)))
    if finding_uid:
        source_events.append(finding_uid)
    source_event_ids = tuple(dict.fromkeys(value for value in source_events if value))
    rule_id = (_first(raw, "rule_id", "detection_id") or _nested_first(raw, "rule", "uid", "id")
               or _nested_first(raw, "finding", "rule_uid", "rule_id"))
    investigation_run_id = _first(raw, "investigation_run_id", "run_id")
    case_id = _first(raw, "case_id", "soc_case_id")
    report_id = _first(raw, "report_id")
    candidates = (
        ("SecurityAlert", soc_alert_id, "security_alert"),
        ("SplunkNotable", notable_id, "splunk_notable"),
        ("SecurityEvent", source_event_ids[0] if source_event_ids else None, "security_event"),
        ("InvestigationRun", investigation_run_id, "investigation_run"),
        ("SOCCase", case_id, "soc_case"),
        ("Report", report_id, "report"),
        ("DetectionRule", rule_id, "detection_rule"),
    )
    for entity_type, identifier, event_type in candidates:
        if identifier:
            return SourceRecordClassification(
                entity_type, identifier, event_type, soc_alert_id, notable_id, source_event_ids,
                finding_uid, rule_id, investigation_run_id, case_id, report_id,
            )
    raise NormalizationError("missing_source_identity", "no durable alert, notable, event, run, case, report, or rule identifier")


def _source_content(value: Any) -> Any:
    delivery_fields = {"delivery_id", "processed_at", "processing_time", "received_at", "ingested_at", "ingestion_time"}
    if isinstance(value, Mapping):
        return {str(key): _source_content(item) for key, item in value.items() if str(key).casefold() not in delivery_fields}
    if isinstance(value, (list, tuple)):
        return [_source_content(item) for item in value]
    return value



SOURCE_CONTAINERS = ("raw_alert", "raw_event", "ocsf_event", "raw_data", "data")
OBSERVATION_ROOTS = (
    set(FIELD_TYPES) | UNSTRUCTURED_FIELDS | SOURCE_ENDPOINT_FIELDS | DESTINATION_ENDPOINT_FIELDS
    | {"alert_fields", "annotations", "assets", "entities", "iocs"}
)
DIRECTIONAL = {"source_address", "destination_address", "source_host", "destination_host"}
AUTHORITY_ROLES = DIRECTIONAL | {"host", "user"}
ROLE_PRIORITY = {"source_address": 0, "destination_address": 0, "host": 0, "user": 0,
                 "source_host": 0, "destination_host": 0, "technique": 1}



def _reviewed_observation_path(field: str) -> bool:
    parts = field.casefold().split(".")
    if parts[0] == "alert_fields":
        parts = parts[1:]
    if len(parts) == 1:
        return parts[0] in FIELD_TYPES or parts[0] in UNSTRUCTURED_FIELDS
    if len(parts) == 2:
        if parts[0] == "annotations":
            return parts[1] in {"mitre_attack", "mitre_techniques", "technique_id"}
        if parts[0] in SOURCE_ENDPOINT_FIELDS or parts[0] in DESTINATION_ENDPOINT_FIELDS:
            return parts[1] in {"address", "ip", "ipaddress", "ip_address", "host", "hostname"}
    if len(parts) == 3 and parts[1].isdigit():
        if parts[0] in {"entities", "iocs"}:
            return parts[2] == "value"
        if parts[0] == "assets":
            return parts[2] in {"entity", "host", "hostname", "username", "user", "ip", "ip_address"}
    return False


def _observation_layers(record: Mapping[str, Any], prefix: str = "raw_record"):
    """Read each actual source wrapper once, keeping the original field path."""
    yield prefix, record
    for key in (SOURCE_CONTAINERS + ("alert",) if prefix == "raw_record" else SOURCE_CONTAINERS):
        nested = record.get(key)
        if key == "raw_data" and isinstance(nested, str):
            from soorin.contracts.json_input import load_object
            nested = load_object(nested)
        if isinstance(nested, Mapping):
            yield from _observation_layers(nested, f"{prefix}.{key}")

def _normalized_scope(value: str) -> str | None:
    scope = bounded_source_name(value)
    return normalize_text(scope).casefold() if scope else None


def _structured_scope(raw: Mapping[str, Any], layer: Mapping[str, Any], field: str) -> str | None:
    leaf = field.rsplit(".", 1)[-1]
    for source in (layer, raw):
        scopes = source.get("network_scopes")
        scope = (scopes.get(field) or scopes.get(leaf)) if isinstance(scopes, Mapping) else None
        if scope is not None:
            if not isinstance(scope, str):
                raise NormalizationError("invalid_network_scope", "network scope must be a string")
            return _normalized_scope(scope)
        scope = _first(source, "network_scope", "network_id", "vpc_id", "subnet_id")
        if scope:
            return _normalized_scope(scope)
    return None


def _safe_attributes(value: Any) -> Any:
    if isinstance(value, Mapping):
        return {key: _safe_attributes(item) for key, item in minimize(value).items()
                if re.fullmatch(r"[A-Za-z0-9_.-]{1,64}", str(key))}
    if isinstance(value, (tuple, list)):
        return [_safe_attributes(item) for item in value[:32]]
    if isinstance(value, str):
        return bounded_source_name(value, limit=512)
    return value


def normalize_llm_payload(
    value: Mapping[str, Any] | str | None, *, tenant_id: str, source_instance: str,
    raw_record: Mapping[str, Any] | None = None, observed_at: str | None = None,
    recorded_at: str | None = None, delivery_id: str | None = None,
) -> NormalizedSplunkEvent:
    raw = _unwrap_record(raw_record, tenant_id=tenant_id, source_instance=source_instance)
    if value is None:
        value = raw.get('llm_payload')
        if isinstance(value, str):
            from soorin.contracts.json_input import load_object
            value = load_object(value)
    warnings: list[str] = []
    try:
        payload = _mapping(value, "llm_payload", allow_missing=False)
    except NormalizationError as exc:
        if not raw:
            raise
        payload = {}
        warnings.append(exc.code)
    if not payload:
        warnings.append("missing_llm_payload_compact_fallback")

    classification = classify_source_record(raw, payload)
    source_record_id = classification.primary_id
    record_identity = json.dumps((classification.event_type, source_record_id), separators=(",", ":"))
    raw_event_time = _first(raw, "event_time")
    raw_alert_time = _first(raw, "alert_time", "_time", "created_at")
    event_time = raw_event_time or _first(payload, "event_time")
    alert_time = raw_alert_time or _first(payload, "alert_time") or event_time
    for authoritative, enriched in ((raw_event_time, _first(payload, "event_time")),
                                    (raw_alert_time, _first(payload, "alert_time"))):
        if authoritative and enriched and authoritative != enriched:
            warnings.append("enriched_timestamp_conflicts_with_source")
    if not event_time:
        if not alert_time:
            raise NormalizationError("missing_timestamp", "event_time and alert_time are both absent")
        event_time = alert_time
        warnings.append("event_time_fell_back_to_alert_time")
    # Stable occurrence time is not a source revision clock. Prefer an explicit
    # source update timestamp; delivery/processing time never establishes order.
    source_observed_at = (_first(raw, "source_updated_at", "updated_at", "last_modified")
                          or _first(payload, "source_updated_at", "updated_at", "last_modified")
                          or alert_time or event_time)
    processing_time = recorded_at or observed_at or _now()
    source_revision_id = _first(raw, "source_revision_id", "revision_id", "revision", "_version")

    entity_rows: list[CanonicalEntity] = []
    entity_by_pair: dict[tuple[str, str, str | None], CanonicalEntity] = {}

    def add_entity(entity_type: str, identifier: str, authority_name: str) -> CanonicalEntity:
        decision = resolve_identity(IdentityInput(tenant_id, "splunk", source_instance, entity_type, identifier, identifier))
        pair = entity_type, decision.normalized_value, None
        if pair in entity_by_pair:
            return entity_by_pair[pair]
        display = None
        if entity_type == "SecurityAlert" or (entity_type == "SplunkNotable" and not classification.soc_alert_id):
            display = bounded_source_name(_first(raw, "alert_title", "title"), limit=512)
            display = display or bounded_source_name(_first(payload, "alert_title", "title"), limit=512)
        elif entity_type == "DetectionRule":
            display = bounded_source_name(_first(raw, "rule_name", "search_name"))
        entity = CanonicalEntity(
            decision.canonical_key, entity_type, decision.normalized_value,
            source_identifiers={authority_name: identifier}, attributes={"identity_status": decision.status},
            aliases=(display,) if display and display != decision.normalized_value else (),
        )
        entity_rows.append(entity)
        entity_by_pair[pair] = entity
        return entity

    explicit: dict[str, CanonicalEntity] = {}
    explicit_values = (
        ("SecurityAlert", classification.soc_alert_id, "soc_alert_row_id"),
        ("SplunkNotable", classification.notable_id, "splunk_notable_id"),
        ("InvestigationRun", classification.investigation_run_id, "investigation_run_id"),
        ("SOCCase", classification.case_id, "soc_case_id"),
        ("Report", classification.report_id, "report_id"),
        ("DetectionRule", classification.rule_id, "splunk_rule_id"),
    )
    for entity_type, identifier, authority_name in explicit_values:
        if identifier:
            explicit[entity_type] = add_entity(entity_type, identifier, authority_name)
    event_entities = [add_entity("SecurityEvent", identifier, "source_event_id") for identifier in classification.source_event_ids]
    if classification.primary_type not in explicit and classification.primary_type != "SecurityEvent":
        explicit[classification.primary_type] = add_entity(classification.primary_type, classification.primary_id, "source_record_id")
    anchor = explicit.get(classification.primary_type) or event_entities[0]

    authoritative_fields = {
        "notable_id", "source_guid", "source_event_id", "event_id", "detection_id", "rule_id", "case_id",
        "soc_case_id", "investigation_run_id", "run_id", "report_id", "ticket_id", "jira_key",
    }
    evidence_id = f"splunk:{source_record_id}"
    field_evidence: dict[str, str] = {}
    source_layers = tuple(_observation_layers(raw_record or {}))

    def remember_field(path: str) -> str:
        return field_evidence.setdefault(path, "splunk-field:" + hashlib.sha256(
            f"{source_record_id}\0{path}".encode()
        ).hexdigest())

    def identity_evidence(identifier: str, *fields: str) -> tuple[str, ...]:
        for prefix, layer in (*source_layers, ("llm_payload", payload)):
            for field in fields:
                current = layer
                for part in field.split("."):
                    current = current.get(part) if isinstance(current, Mapping) else None
                if identifier in _strings(current):
                    return (remember_field(f"{prefix}.{field}"),)
        return (evidence_id,)

    facts: list[TemporalFact] = []
    relations_by_key: dict[tuple[str, str, str], KnowledgeRelation] = {}

    def relate(subject: CanonicalEntity, relation_type: str, obj: CanonicalEntity, *,
               paths: tuple[str, ...] = (), confidence: str | None = None) -> None:
        if subject.entity_id == obj.entity_id:
            return
        key = subject.entity_id, relation_type, obj.entity_id
        existing = relations_by_key.get(key)
        if existing:
            paths = tuple(dict.fromkeys((*existing.evidence_ids, *paths)))
        relations_by_key[key] = KnowledgeRelation(
            "rel:" + hashlib.sha256("|".join(key).encode()).hexdigest(),
            relation_type, subject.entity_id, obj.entity_id,
            confidence_category=confidence or (
                "asserted" if relation_type in {"CORRELATED_WITH", "MAPPED_TO_TECHNIQUE", "PART_OF_CASE"} else "observed"
            ),
            valid_from=event_time, evidence_ids=paths or (evidence_id,),
        )

    notable = explicit.get("SplunkNotable")
    if anchor.entity_type == "SecurityAlert" and notable:
        relate(anchor, "CORRELATED_WITH", notable, paths=identity_evidence(
            classification.notable_id, "notable_id", "source_guid", "alert_id",
        ))
    case = explicit.get("SOCCase")
    if case and anchor.entity_type in {"SecurityAlert", "SplunkNotable", "InvestigationRun", "Report"}:
        relate(anchor, "PART_OF_CASE", case, paths=identity_evidence(classification.case_id, "case_id", "soc_case_id"))
    evidence_anchor = anchor if anchor.entity_type in {"SecurityAlert", "SplunkNotable"} else (notable or anchor)
    for source_event in event_entities:
        relate(evidence_anchor, "SUPPORTED_BY", source_event, paths=identity_evidence(
            source_event.source_identifiers["source_event_id"], "source_event_ids", "source_event_id",
            "event_id", "finding.uid", "finding.id",
        ))
    if explicit.get("DetectionRule") and evidence_anchor.entity_type in {"SecurityAlert", "SplunkNotable"}:
        relate(evidence_anchor, "DETECTED_BY", explicit["DetectionRule"], paths=identity_evidence(
            classification.rule_id, "rule_id", "detection_id", "rule.uid", "rule.id",
            "finding.rule_uid", "finding.rule_id",
        ))
    observations = []
    for prefix, layer in (*source_layers, ("llm_payload", payload)):
        selected = {key: val for key, val in layer.items() if key.casefold() in OBSERVATION_ROOTS}
        extracted = extract_entities(selected, source_record_reference=source_record_id, timestamp_context=event_time)
        if extracted.errors:
            warnings.append("extraction:invalid_or_unsupported_observation")
        for result in extracted.entities:
            path = f"{prefix}.{result.source_field}"
            if len(path) <= 144 and re.fullmatch(r"[a-zA-Z0-9_.-]+", path) and _reviewed_observation_path(result.source_field):
                observations.append((prefix, path, layer, result))
            else:
                warnings.append("extraction:unsupported_observation_path")
    observations.sort(key=lambda row: (
        row[0] == "llm_payload", ROLE_PRIORITY.get(row[3].semantic_role, 2),
        row[3].extraction_method != "structured_field", row[1], row[3].normalized_value,
    ))
    raw_roles: dict[str, set[str]] = {}
    first_for_role, remaining = [], []
    for row in observations:
        prefix, _, _, result = row
        role = result.semantic_role
        if prefix != "llm_payload" and role in AUTHORITY_ROLES:
            (remaining if role in raw_roles else first_for_role).append(row)
            raw_roles.setdefault(role, set()).add(result.normalized_value)
        else:
            remaining.append(row)

    open_evidence: dict[tuple[str, str], tuple[str, set[str]]] = {}
    selected_observations = set()
    for prefix, path, layer, result in (*first_for_role, *remaining):
        enriched = prefix == "llm_payload"
        role = result.semantic_role
        leaf = result.source_field.rsplit(".", 1)[-1].casefold()
        if leaf == "alert_id":
            continue
        alternate = enriched and role in raw_roles
        if alternate:
            if result.normalized_value in raw_roles[role]:
                continue
            warnings.append("enriched_observation_conflicts_with_source")
        scope = None
        if result.entity_type == "IPAddress" and not enriched and result.extraction_method == "structured_field":
            scope = _structured_scope(raw, layer, result.source_field)
        authoritative = result.original_value if leaf in authoritative_fields and (not enriched or result.entity_type == "Ticket") else None
        pair = result.entity_type, result.normalized_value, scope
        if result.entity_type in explicit and (authoritative or result.entity_type == "DetectionRule"):
            continue
        if result.entity_type == "SecurityEvent" and leaf in authoritative_fields:
            continue
        entity = entity_by_pair.get(pair)
        # Keep the existing Statements budgets. Rank structured source roles
        # first and report omitted lower-priority observations deterministically.
        observation_key = (role, pair, enriched)
        if ((observation_key not in selected_observations and len(selected_observations) >= 32)
                or (path not in field_evidence and len(field_evidence) >= 16)):
            warnings.append("observation_budget_reached")
            continue
        if entity is None:
            decision = resolve_identity(IdentityInput(
                tenant_id, "splunk", source_instance, result.entity_type, result.normalized_value,
                authoritative, scope, source_scoped_provisional=True, unscoped_record=record_identity,
            ))
            entity = CanonicalEntity(
                decision.canonical_key, result.entity_type, decision.normalized_value,
                source_identifiers={leaf: result.original_value} if authoritative else {},
                aliases=(result.original_value,) if not authoritative and result.original_value != decision.normalized_value else (),
                scope=scope, provisional=not decision.automatic,
                attributes={"source_field": path, "identity_status": decision.status},
            )
            entity_rows.append(entity)
            entity_by_pair[pair] = entity
        field_id = remember_field(path)
        selected_observations.add(observation_key)
        supported_anchor = evidence_anchor.entity_type in {"SecurityAlert", "SplunkNotable", "SecurityEvent"}
        if entity.entity_type == "Ticket":
            ticket_subject = case or explicit.get("SecurityAlert")
            if ticket_subject:
                relate(ticket_subject, "TRACKED_BY_TICKET", entity, paths=(field_id,))
                continue
            warnings.append("ticket_link_requires_alert_or_case")
        if entity.entity_id == evidence_anchor.entity_id:
            continue
        if supported_anchor:
            reviewed = {
                "host": "OBSERVED_ON", "source_address": "ORIGINATED_FROM",
                "user": "INVOLVES_USER", "technique": "MAPPED_TO_TECHNIQUE",
            }.get(role)
            if reviewed and (not enriched or (not alternate and role in {"user", "technique"})):
                relate(evidence_anchor, reviewed, entity, paths=(field_id,),
                       confidence="asserted" if enriched or role == "technique" else "observed")
                continue
        predicate = {
            "source_address": "reported source address" if enriched else "source address",
            "destination_address": "reported destination address" if enriched else "destination address",
            "source_host": "reported source host" if enriched else "source host",
            "destination_host": "reported destination host" if enriched else "destination host",
            "host": "reported host", "user": "reported user", "technique": "reported technique",
            "indicator": "references indicator", "mention": "mentions entity", "address": "unspecified address",
            "affected_host": "reported affected host",
        }.get(role, "reported entity")
        confidence = "asserted" if enriched or role not in DIRECTIONAL else "observed"
        _, paths = open_evidence.setdefault((predicate, entity.entity_id), (confidence, set()))
        paths.add(field_id)

    for (predicate, object_id), (confidence, paths) in open_evidence.items():
        key = f"{evidence_anchor.entity_id}|{predicate}|{object_id}"
        facts.append(TemporalFact(
            "fact:" + hashlib.sha256(key.encode()).hexdigest(), evidence_anchor.entity_id,
            predicate, processing_time, object_entity_id=object_id, valid_from=event_time,
            evidence_ids=tuple(sorted(paths)), confidence_category=confidence,
        ))

    identifiers = {
        "soc_alert_id": classification.soc_alert_id, "notable_id": classification.notable_id,
        "source_event_id": classification.source_event_ids[0] if classification.source_event_ids else None,
        "source_event_ids": list(classification.source_event_ids), "finding_uid": classification.finding_uid,
        "rule_id": classification.rule_id, "investigation_run_id": classification.investigation_run_id,
        "case_id": classification.case_id, "report_id": classification.report_id,
    }
    verified = {
        "tenant_id": tenant_id, "source_system": "splunk", "source_instance": source_instance,
        "source_record_id": source_record_id, "source_record_type": classification.primary_type,
        "identifiers": {key: value for key, value in identifiers.items() if value not in (None, [], ())},
        "event_time": event_time, "alert_time": alert_time,
        "event_time_source": (
            bounded_source_name(_first(raw, "event_time_source")) or "raw_record" if raw_event_time
            else bounded_source_name(_first(payload, "event_time_source")) or "unknown"
        ),
    }
    reported_keys = (
        "severity", "finding_count", "risk_score", "risk_object", "risk_object_type", "entity", "entity_type",
        "detection_type", "security_domain", "investigation_type", "date_context", "time_window",
    )
    reported = {key: payload[key] for key in reported_keys if key in payload}
    analyst = _mapping(raw.get("analyst_labels"), "analyst_labels", allow_missing=True)
    retrieval_hints = {"investigation_hint": payload.get("investigation_hint")} if payload.get("investigation_hint") else {}
    attributes = {
        "verified_source_metadata": verified,
        "reported_observations": _safe_attributes(reported), "analyst_assertions": _safe_attributes(analyst),
        "retrieval_hints": {},
        "semantic_caveats": {
            "risk_score": "vendor accumulated risk; not a probability",
            "rule_configuration": "current configuration may differ from fire-time configuration",
            "investigation_hint": "retrieval guidance; not evidence",
        },
    }
    # Titles are source descriptions, never identity authority. Preserve only
    # explicitly named title fields as a bounded, versioned search projection.
    # The original source checksum remains in evidence; checksum v3 itself is
    # unchanged. Historical retries must replay their original canonical bytes.
    title = next(iter(anchor.aliases), None) if anchor.entity_type in {"SecurityAlert", "SplunkNotable"} else None
    if title:
        attributes['searchable_metadata'] = {'version':'soorin.soc.search-metadata.v1',
            'alert_title':' '.join(title.split())[:512]}
    if warnings:
        attributes["normalization_warnings"] = sorted(set(warnings))
    evidence_content = _source_content({"raw_record": raw, "llm_payload": payload})
    evidence = EvidenceReference(
        evidence_id=evidence_id, source_record_id=source_record_id,
        field_path="llm_payload" if payload else "raw_record",
        source_uri=safe_uri(_first(raw, "source_uri", "record_uri"), schemes=("http", "https", "splunk")),
        observed_at=source_observed_at, source_system="splunk", source_instance=source_instance,
        source_event_ids=classification.source_event_ids, source_revision_id=source_revision_id,
        checksum=hashlib.sha256(json.dumps(evidence_content, sort_keys=True, separators=(",", ":"), default=str).encode()).hexdigest(),
    )
    provenance = tuple(
        replace(evidence, evidence_id=field_id, field_path=path, source_uri=None,
                checksum=None, source_event_ids=())
        for path, field_id in sorted(field_evidence.items())
    )
    source_references = tuple(dict.fromkeys(identifier for identifier in (
        classification.soc_alert_id, classification.notable_id, *classification.source_event_ids,
        classification.rule_id, classification.investigation_run_id, classification.case_id, classification.report_id,
    ) if identifier))
    event = SecurityKnowledgeEvent(
        tenant_id=tenant_id, source_system="splunk", source_instance=source_instance,
        source_record_id=source_record_id,
        event_id=f"splunk:{tenant_id}:{source_instance}:{classification.primary_type}:{source_record_id}",
        event_type=classification.event_type, event_time=event_time, observed_at=source_observed_at,
        recorded_at=processing_time, processed_at=processing_time, source_revision_id=source_revision_id,
        delivery_id=delivery_id, entities=tuple(entity_rows), relations=tuple(relations_by_key.values()), facts=tuple(facts),
        evidence=(evidence, *provenance),
        attributes=attributes,
        vendor_fields={},  # Source bytes remain at their authority; checksum preserves provenance.
        source_references=source_references,
        curated_payload_version="agentic-soc.splunk.llm-payload.v1" if payload else None,
    )
    return NormalizedSplunkEvent(
        event, verified, reported, (), analyst, (), retrieval_hints, tuple(dict.fromkeys(warnings)),
    )
