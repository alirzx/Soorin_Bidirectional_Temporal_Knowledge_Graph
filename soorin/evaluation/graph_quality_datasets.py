"""Offline, deterministic graph-quality qualification with synthetic ground truth."""
from __future__ import annotations

import argparse
from collections import Counter, defaultdict
from dataclasses import dataclass
import json
import resource
from time import perf_counter
from uuid import UUID

from soorin.adapters.soc_derived import CASE_PROFILE, TRIAGE_PROFILE, normalize_derived
from soorin.adapters.splunk import normalize_llm_payload
from soorin.adapters.utopia import StatementsAdapter

WHEN = "2026-11-30T10:00:00Z"
VALID_FROM = "2026-11-30T10:00:00.000000Z"
TITLE = "Synthetic shared alert title"


@dataclass(frozen=True)
class Entity:
    kind: str
    value: str
    scope: str | None = None


@dataclass(frozen=True)
class Link:
    predicate: str
    subject: Entity
    object: Entity
    fields: tuple[str, ...]
    valid_from: str = VALID_FROM


@dataclass(frozen=True)
class Example:
    record: dict
    payload: dict | None
    instance: str
    tenant: str
    entities: frozenset[Entity]
    links: frozenset[Link]
    title: str | None
    profile: str = "splunk"
    literal: tuple[str, str] | None = None


def _alert(index, raw, expected, *, payload=None, scope=None, instance="fixture", tenant="blue"):
    alert = Entity("SecurityAlert", str(UUID(int=index)))
    record = {"alert_row_id": alert.value, "event_time": WHEN, "title": TITLE, **raw}
    if scope:
        record["network_scope"] = scope
    links = frozenset(Link(pred, alert, obj, (field,)) for pred, obj, field in expected)
    return Example(record, payload, instance, tenant, frozenset({alert, *(link.object for link in links)}), links, TITLE)


def _derived(index, case):
    alert = Entity("SecurityAlert", str(UUID(int=index + 30000)))
    revision = str(UUID(int=index + 40000))
    if case:
        entity = Entity("SOCCase", str(UUID(int=index)))
        title = f"Synthetic case {index}"
        record = {"case_id": entity.value, "revision_id": revision, "observed_at": WHEN,
                  "created_at": WHEN, "part": 0, "part_count": 1, "alert_count": 1,
                  "binding_alert_count": 1, "member_alert_ids": [alert.value], "title": title}
        link = Link("part of case", alert, entity, ("record",))
        return Example(record, None, "fixture", "blue", frozenset({entity, alert}),
                       frozenset({link}), None, CASE_PROFILE, ("soc title", title))
    entity = Entity("TriageDecision", str(UUID(int=index)))
    record = {"decision_id": entity.value, "alert_row_id": alert.value,
              "investigation_run_id": revision, "agent_id": "auto_triage:memory",
              "verdict": "needs_review", "confidence": 0.1, "confidence_semantics": "soc_reported_score_0_1",
              "decided_at": WHEN, "decision_source": "memory"}
    links = frozenset({
        Link("has decision", alert, entity, ("record",)),
    })
    # The current contract keeps the investigation run in attributed metadata.
    return Example(record, None, "fixture", "blue", frozenset({entity, alert}), links,
                   None, TRIAGE_PROFILE, ("soc verdict", "needs_review"))


def _diverse(index, variant):
    ip = Entity("IPAddress", "192.0.2.19")
    host = Entity("Host", "dc01.example")
    if variant == 0:
        return _alert(index, {"source_ip": ip.value}, [("originated from", ip, "raw_record.source_ip")])
    if variant == 1:
        dest = Entity("IPAddress", "2001:db8::8")
        return _alert(index, {"dst_endpoint": {"ip": "2001:0db8:0:0::8", "hostname": "DC01.EXAMPLE"}},
                      [("destination address", dest, "raw_record.dst_endpoint.ip"),
                       ("destination host", host, "raw_record.dst_endpoint.hostname")])
    if variant == 2:
        usr, ioc = Entity("UserAccount", "lab\\analyst"), Entity("Indicator", "a" * 64)
        return _alert(index, {}, [("involves user", usr, "llm_payload.alert_fields.user"),
                                  ("references indicator", ioc, "llm_payload.iocs.0.value")],
                      payload={"alert_fields": {"user": "LAB\\Analyst"}, "iocs": [{"type": "hash", "value": ioc.value}]})
    if variant == 3:
        return _alert(index, {"raw_event": {"host": host.value, "src_ip": ip.value}},
                      [("observed on", host, "raw_record.raw_event.host"),
                       ("originated from", ip, "raw_record.raw_event.src_ip"),
                       ("reported host", Entity("Host", "different.example"), "llm_payload.host"),
                       ("reported source address", Entity("IPAddress", "198.51.100.40"), "llm_payload.src_ip")],
                      payload={"host": "different.example", "src_ip": "198.51.100.40"})
    if variant == 4:
        technique = Entity("MITRETechnique", "T1110.003")
        return _alert(index, {"remote_ip": ip.value},
                      [("unspecified address", ip, "raw_record.remote_ip"),
                       ("mapped to technique", technique, "llm_payload.annotations.mitre_attack")],
                      payload={"annotations": {"mitre_attack": [technique.value]}})
    if variant == 5:
        return _alert(index, {"src_ip": "999.1.1.1"},
                      [("mentions entity", ip, "llm_payload.description")],
                      payload={"description": f"Text mentions {ip.value}", "entities": [{"type": "unknown", "value": "opaque"}]})
    if variant == 6:
        return _derived(index, True)
    if variant == 7:
        return _derived(index, False)
    if variant == 8:
        return _alert(index, {}, [("reported source address", ip, "llm_payload.alert_fields.src_ip")],
                      payload={"alert_fields": {"src_ip": ip.value}})
    return _alert(index, {"src_ip": None}, [])


def dataset(label):
    if label == "A":
        for i in range(20):
            address = Entity("IPAddress", "192.0.2.10", "vpc-a")
            other = address if i % 2 else Entity("IPAddress", "192.0.2.20", "vpc-a")
            yield _alert(1 + i, {"src_ip": address.value, "dest_ip": other.value},
                         [("originated from", address, "raw_record.src_ip"),
                          ("destination address", other, "raw_record.dest_ip")], scope="vpc-a")
    elif label == "B":
        for i in range(100):
            yield _diverse(101 + i, i % 10)
    elif label == "C":
        address = Entity("IPAddress", "192.0.2.55", "verified-vpc-shared")
        for i in range(250):
            yield _alert(501 + i, {"src_ip": address.value},
                         [("originated from", address, "raw_record.src_ip")], scope=address.scope)
    elif label == "D":
        for i in range(500):
            scope = None if i % 5 == 0 else f"vpc-{i % 7}"
            ip = Entity("IPAddress", "10.0.0.1" if i % 2 == 0 else "198.51.100.5", scope)
            host = Entity("Host", "shared.example")
            change = "10:00:00" if i % 2 == 0 else "11:00:00"
            case = _alert(1001 + i, {"src_ip": ip.value, "host": host.value,
                                   "event_time": f"2026-11-30T{change}Z"},
                          [("originated from", ip, "raw_record.src_ip"),
                           ("observed on", host, "raw_record.host")],
                          scope=scope, instance=f"fixture-{i % 4}", tenant=f"tenant-{i % 3}")
            yield Example(case.record, case.payload, case.instance, case.tenant, case.entities,
                          frozenset(Link(link.predicate, link.subject, link.object, link.fields,
                                         f"2026-11-30T{change}.000000Z") for link in case.links), case.title)
    elif label == "E":
        for i in range(5000):
            yield _diverse(5001 + i, i % 10)
    else:
        raise ValueError("unknown_dataset")


def _normalize(item, delivery=None):
    if item.profile != "splunk":
        return normalize_derived(item.profile, item.record, tenant_id=item.tenant, source_instance=item.instance)
    return normalize_llm_payload(
        item.payload, raw_record=item.record, tenant_id=item.tenant, source_instance=item.instance,
        delivery_id=delivery, recorded_at=WHEN if delivery is None else "2026-12-01T10:00:00Z",
    ).event


def _score(actual, expected):
    return len(actual & expected), len(actual - expected), len(expected - actual)


def evaluate(label):
    totals = Counter()
    identities = defaultdict(set)
    visible = defaultdict(set)
    expected_names = defaultdict(set)
    hub_alert_ids, hub_ip_ids = set(), set()
    adapter = StatementsAdapter()
    started = perf_counter()
    normalization_seconds = 0.0
    for item in dataset(label):
        totals["records"] += 1
        try:
            t = perf_counter()
            event = _normalize(item)
            normalization_seconds += perf_counter() - t
            payload = adapter.render(event)
        except (ValueError, KeyError) as error:
            totals["rejected"] += 1
            totals[f"rejection:{getattr(error, 'code', type(error).__name__)}"] += 1
            continue
        entities = {e.entity_id: Entity(e.entity_type, e.normalized_value, e.scope) for e in event.entities}
        for eid, value in entities.items():
            observation = item.record["alert_row_id"] if value.kind == "IPAddress" and value.scope is None else None
            identities[eid].add((item.tenant, item.instance, value, observation))
        evidence = {item.evidence_id: item.field_path or "record" for item in event.evidence}
        relations = {
            Link(rel.relation_type.casefold().replace("_", " "),
                 entities[rel.subject_entity_id], entities[rel.object_entity_id],
                 tuple(sorted(evidence[eid] for eid in rel.evidence_ids if eid in evidence)), rel.valid_from)
            for rel in event.relations
        } | {
            Link(fact.predicate, entities[fact.subject_entity_id], entities[fact.object_entity_id],
                 tuple(sorted(evidence[eid] for eid in fact.evidence_ids if eid in evidence)), fact.valid_from)
            for fact in event.facts if fact.object_entity_id
        }
        for kind, results in (("entity", _score(set(entities.values()), item.entities)),
                              ("relationship", _score(relations, item.links))):
            for metric, count in zip(("true_positive", "false_positive", "false_negative"), results):
                totals[f"{kind}_{metric}"] += count
        role_labels = {"originated from", "destination address", "reported source address", "reported destination address"}
        roles = {link for link in relations if link.predicate in role_labels}
        expected_roles = {link for link in item.links if link.predicate in role_labels}
        totals["role_expected"] += len(expected_roles)
        totals["role_correct"] += len(roles & expected_roles)
        totals["unsupported_direction"] += len(roles - expected_roles)
        totals["provenance_expected"] += len(item.links)
        totals["provenance_exact"] += len(relations & item.links)
        all_edge_count = len(event.relations) + sum(fact.object_entity_id is not None for fact in event.facts)
        totals["duplicate_relationships"] += all_edge_count - len(relations)
        totals["duplicate_entities"] += len(event.entities) - len(entities)
        totals["rendered_records"] += 1

        if item.title:
            alert_id = next(eid for eid, e in entities.items() if e.kind == "SecurityAlert")
            scope = (item.tenant, item.instance)
            expected_names[scope].add(alert_id)
            visible[scope].update((eid, value.casefold()) for eid, value, _ in payload["n"] if eid in entities)
            totals["name_expected"] += 1
            totals["name_present"] += int([alert_id, item.title, None] in payload["n"])
        if item.literal:
            totals["derived_label_expected"] += 1
            totals["derived_label_present"] += int(any((row[2], row[4]) == item.literal for row in payload["s"]))
        if label == "C":
            hub_alert_ids.update(eid for eid, entity in entities.items() if entity.kind == "SecurityAlert")
            hub_ip_ids.update(eid for eid, entity in entities.items() if entity.kind == "IPAddress")
        replay = _normalize(item, "synthetic-replay")
        totals["replays_matched"] += int(event.content_checksum == replay.content_checksum and
                                         adapter.render(replay) == payload)
    totals["false_merge_keys"] = sum(len(scopes) > 1 for scopes in identities.values())
    totals["identity_keys"] = len(identities)
    by_observation = Counter(scope for found in identities.values() for scope in found)
    totals["split_or_duplicate_keys"] = sum(count - 1 for count in by_observation.values())
    totals["hub_distinct_alerts"] = len(hub_alert_ids)
    totals["hub_distinct_addresses"] = len(hub_ip_ids)
    totals["offline_name_queries"] = len(expected_names)
    for scope, expected in expected_names.items():
        labels = visible[scope]
        totals["offline_exact_name_queries_matched"] += int({eid for eid, value in labels if value == TITLE.casefold()} == expected)
        totals["offline_partial_name_queries_matched"] += int({eid for eid, value in labels if "shared alert" in value} == expected)
    result = dict(sorted(totals.items()))
    for kind in ("entity", "relationship"):
        tp, fp, fn = (totals[f"{kind}_{metric}"] for metric in ("true_positive", "false_positive", "false_negative"))
        result[f"{kind}_precision"] = tp / (tp + fp) if tp + fp else None
        result[f"{kind}_recall"] = tp / (tp + fn) if tp + fn else None
    result.update(
        normalization_seconds=round(normalization_seconds, 4), elapsed_seconds=round(perf_counter() - started, 4),
        normalized_records_per_second=round((totals["records"] - totals["rejected"]) / (normalization_seconds or 1), 1),
        extracted_entities_per_normalization_second=round(totals["entity_true_positive"] / (normalization_seconds or 1), 1),
        mapped_links_per_normalization_second=round(totals["relationship_true_positive"] / (normalization_seconds or 1), 1),
        peak_rss_kib=resource.getrusage(resource.RUSAGE_SELF).ru_maxrss,
    )
    failed = sum(totals[key] for key in ("rejected", "entity_false_positive", "entity_false_negative",
                 "relationship_false_positive", "relationship_false_negative", "unsupported_direction",
                 "duplicate_relationships", "duplicate_entities", "false_merge_keys", "split_or_duplicate_keys"))
    result["passed"] = (
        failed == 0 and totals["records"] == totals["replays_matched"]
        and totals["name_expected"] == totals["name_present"]
        and totals["derived_label_expected"] == totals["derived_label_present"]
        and totals["offline_name_queries"] == totals["offline_exact_name_queries_matched"]
        == totals["offline_partial_name_queries_matched"]
        and (label != "C" or (len(hub_alert_ids) == 250 and len(hub_ip_ids) == 1))
    )
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dataset", choices=("all", "A", "B", "C", "D", "E"), default="all")
    args = parser.parse_args()
    results = {label: evaluate(label) for label in ("ABCDE" if args.dataset == "all" else args.dataset)}
    print(json.dumps({"synthetic": True, "mode": "offline", "cross_kb_http": "NOT RUN",
                      "postgres_materialization": "NOT RUN", "datasets": results}, indent=2, sort_keys=True))
    return 0 if all(row["passed"] for row in results.values()) else 1


if __name__ == "__main__":
    raise SystemExit(main())
