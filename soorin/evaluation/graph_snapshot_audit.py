"""Read a bounded, already-sanitized single-KB snapshot. No storage access."""
from __future__ import annotations

import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path
import re
from uuid import UUID

from soorin.contracts.json_input import load_object
from soorin.contracts.storage_policy import bounded_source_name
from soorin.extraction.soc_entities import SOURCE_ADDRESS_FIELDS, SOURCE_ENDPOINT_FIELDS

SCHEMA = "soorin.graph-audit-input.v1"
MAX_BYTES = 16 * 1024 * 1024
KEY = re.compile(r"^soorin:[a-z_]+:[a-f0-9]{64}$", re.I)
CHECKSUM = re.compile(r"^[a-f0-9]{64}$")
ONTOLOGY = Path(__file__).resolve().parents[1] / "ontology" / "soc_ontology_v1.yaml"

FINDINGS = (
    "internal_display_name", "missing_name", "missing_alias", "missing_alert_title",
    "unlinked_entity", "missing_provenance", "missing_evidence_reference",
    "unsupported_direction", "ambiguous_network_scope", "cross_source_provisional",
    "high_degree", "duplicate_fact", "duplicate_identity", "domain_range",
    "receipt_document_version", "unsupported_case_or_decision_link", "cross_kb",
)


def _uuid(value):
    try:
        return str(UUID(value))
    except (AttributeError, TypeError, ValueError):
        return None


def _rows(snapshot, collection):
    rows = snapshot.get(collection, [])
    if not isinstance(rows, list) or not all(isinstance(row, dict) for row in rows):
        raise ValueError(f"invalid_{collection}")
    return rows


def _name(value):
    return isinstance(value, str) and not KEY.fullmatch(value) and bool(bounded_source_name(value, limit=512))


def audit(snapshot, *, kb_id, hub_threshold=200, include_ids=False):
    if snapshot.get("schema_version") != SCHEMA or _uuid(snapshot.get("kb_id")) != kb_id or not _uuid(kb_id):
        raise ValueError("invalid_snapshot_scope")
    coverage = snapshot.get("complete", {})
    if not isinstance(coverage, dict) or not isinstance(hub_threshold, int) or hub_threshold < 1:
        raise ValueError("invalid_snapshot_coverage")
    ontology = json.loads(ONTOLOGY.read_text())
    relation_types = {row["key"]: row for row in ontology["relation_types"]}
    counts = dict.fromkeys(FINDINGS, 0)
    insufficient = Counter()
    samples = defaultdict(set)

    def finding(key, row_id=None):
        counts[key] += 1
        if include_ids and len(samples[key]) < 20 and (allowed := _uuid(row_id)):
            samples[key].add(allowed)

    entities, evidence, identities = {}, {}, {}
    observations, duplicates, adjacency = {}, set(), defaultdict(set)
    totals = {}

    def scope_rows(collection):
        rows = _rows(snapshot, collection)
        totals[collection] = len(rows)
        for row in rows:
            if _uuid(row.get("kb_id")) == kb_id:
                yield row
            else:
                finding("cross_kb", row.get("id"))

    for row in scope_rows("entities"):
        row_id = _uuid(row.get("id"))
        if row_id is None:
            insufficient["entity_id"] += 1
            continue
        if row_id in entities:
            finding("duplicate_identity", row_id)
        entities[row_id] = row
        key = row.get("canonical_key")
        if isinstance(key, str) and KEY.fullmatch(key):
            if key in identities and identities[key] != row_id:
                finding("duplicate_identity", row_id)
            identities[key] = row_id
        label = row.get("name")
        aliases = row.get("aliases", [])
        if isinstance(label, str) and KEY.fullmatch(label):
            finding("internal_display_name", row_id)
        for test, present in (("missing_name", _name(label)),
                              ("missing_alias", isinstance(aliases, list) and any(map(_name, aliases))),
                              ("missing_alert_title", _name(row.get("alert_title")))):
            if not present and (test != "missing_alert_title" or row.get("type") == "security_alert"):
                if coverage.get("names") is True:
                    finding(test, row_id)
                else:
                    insufficient[test] += 1
        if row.get("type") == "ip_address" and not row.get("network_scope"):
            if coverage.get("identity") is True:
                finding("ambiguous_network_scope", row_id)
            else:
                insufficient["network_scope"] += 1
        if row.get("provisional") is True:
            namespaces = row.get("source_namespaces")
            if isinstance(namespaces, list) and len({val for val in namespaces if isinstance(val, str)}) > 1:
                finding("cross_source_provisional", row_id)
            elif coverage.get("identity") is not True:
                insufficient["source_namespace"] += 1

    for item in scope_rows("evidence"):
        if isinstance(item.get("id"), str):
            evidence[item["id"]] = item

    for row in scope_rows("facts"):
        if row.get("invalidated_at") is not None or row.get("blocked") is True:
            continue
        source, target = _uuid(row.get("subject_id")), _uuid(row.get("object_id"))
        predicate = row.get("predicate")
        if source is None or not isinstance(predicate, str):
            insufficient["fact_shape"] += 1
            continue
        normalized = predicate.casefold().replace(" ", "_")
        row_id = row.get("id")
        relation = relation_types.get(normalized)
        is_role = normalized in {"originated_from", "source_address", "destination_address"}
        if target is not None:
            if source not in entities or target not in entities:
                if coverage.get("entities") is True:
                    finding("cross_kb", row_id)
                else:
                    insufficient["fact_endpoint"] += 1
            elif source != target:
                adjacency[source].add(target)
                adjacency[target].add(source)
        signature = (source, normalized, target, json.dumps(row.get("object_value"), sort_keys=True),
                     str(row.get("valid_from")), str(row.get("valid_to")), row.get("derived") is True)
        if signature in duplicates:
            finding("duplicate_fact", row_id)
        duplicates.add(signature)
        linked = row.get("evidence_ids")
        if not isinstance(linked, list) or not linked:
            if (relation is not None or is_role) and row.get("derived") is not True:
                if coverage.get("evidence") is True:
                    finding("missing_provenance", row_id)
                else:
                    insufficient["missing_provenance"] += 1
            linked = []
        matches = [evidence[eid] for eid in linked if isinstance(eid, str) and eid in evidence]
        if len(matches) != len(linked):
            if coverage.get("evidence") is True:
                finding("missing_evidence_reference", row_id)
            else:
                insufficient["missing_evidence_reference"] += 1
        if is_role:
            source_paths = [item["field_path"].casefold().split(".")
                            for item in matches if isinstance(item.get("field_path"), str)]
            authoritative = [parts for parts in source_paths if parts[0] == "raw_record" and len(parts) > 1]
            if normalized == "destination_address":
                justified = any(parts[-1] in {"dst_ip", "dest_ip", "destination_ip"} or
                                {"dst_endpoint", "dest_endpoint", "destination_endpoint"}.intersection(parts[:-1])
                                for parts in authoritative)
            else:
                justified = any(parts[-1] in SOURCE_ADDRESS_FIELDS or SOURCE_ENDPOINT_FIELDS.intersection(parts[:-1])
                                for parts in authoritative)
            if not justified:
                if coverage.get("evidence") is True:
                    finding("unsupported_direction", row_id)
                else:
                    insufficient["field_provenance"] += 1
        if relation and target in entities and source in entities:
            valid_types = (entities[source].get("type") in relation["domains"] and
                           entities[target].get("type") in relation["ranges"])
            if not valid_types:
                finding("domain_range", row_id)
            if normalized in {"part_of_case", "has_decision"} and (
                not valid_types or (coverage.get("evidence") is True and not matches and row.get("derived") is not True)
            ):
                finding("unsupported_case_or_decision_link", row_id)

    for row_id in entities:
        degree = len(adjacency[row_id])
        if degree >= hub_threshold:
            finding("high_degree", row_id)
        if degree == 0:
            if coverage.get("facts") is True:
                finding("unlinked_entity", row_id)
            else:
                insufficient["unlinked_entity"] += 1

    for row in scope_rows("receipts"):
        if row.get("status") != "bound":
            continue
        expected, historical = row.get("expected_checksum"), row.get("version_checksum")
        if (not isinstance(expected, str) or not isinstance(historical, str)
                or not CHECKSUM.fullmatch(expected) or not CHECKSUM.fullmatch(historical)):
            insufficient["receipt_historical_document"] += 1
        elif expected != historical:
            finding("receipt_document_version", row.get("id"))

    return {
        "schema_version": "soorin.graph-audit-report.v1", "offline": True,
        "kb_id": kb_id, "scope_records": totals, "hub_threshold": hub_threshold,
        "findings": counts, "insufficient_evidence": dict(sorted(insufficient.items())),
        "investigation_ids": {key: sorted(ids) for key, ids in sorted(samples.items()) if ids},
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("--kb-id", type=UUID, required=True)
    parser.add_argument("--hub-threshold", type=int, default=200)
    parser.add_argument("--format", choices=("json", "text"), default="json")
    parser.add_argument("--include-ids", action="store_true", help="Include up to 20 authorized UUIDs per finding")
    args = parser.parse_args()
    try:
        with args.snapshot.open("rb") as source:
            data = load_object(source.read(MAX_BYTES + 1), max_bytes=MAX_BYTES)
        report = audit(data, kb_id=str(args.kb_id), hub_threshold=args.hub_threshold, include_ids=args.include_ids)
    except (OSError, ValueError, RecursionError):
        parser.error("could not read a valid bounded snapshot for the selected knowledge base")
    if args.format == "json":
        print(json.dumps(report, sort_keys=True, indent=2))
    else:
        print("Offline graph audit")
        for group in ("scope_records", "findings", "insufficient_evidence", "investigation_ids"):
            print(f"\n{group.replace('_', ' ').capitalize()}")
            for key, value in report[group].items():
                print(f"  {key.replace('_', ' ')}  {value}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
