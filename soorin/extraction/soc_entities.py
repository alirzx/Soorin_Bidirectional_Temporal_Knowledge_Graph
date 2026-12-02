"""SOC extraction types and field families."""

from __future__ import annotations

FIELD_TYPES: dict[str, str] = {
    "affected_hosts": "Host", "affected_assets": "Host",
    "affected_users": "UserAccount", "affected_ips": "IPAddress",
    "host": "Host", "hostname": "Host", "computer": "Host", "device": "Host", "asset": "Host",
    "dvc": "Host", "dest": "Host", "entity": "Host",
    "src_host": "Host", "source_host": "Host", "dst_host": "Host",
    "dest_host": "Host", "destination_host": "Host",
    "src_ip": "IPAddress", "source_ip": "IPAddress", "clientip": "IPAddress", "ipaddress": "IPAddress",
    "dst_ip": "IPAddress", "dest_ip": "IPAddress", "destination_ip": "IPAddress", "remote_ip": "IPAddress",
    "ip": "IPAddress", "ip_address": "IPAddress",
    "user": "UserAccount", "username": "UserAccount", "user_name": "UserAccount", "accountname": "UserAccount",
    "principal": "UserAccount", "risk_object": "UserAccount",
    "alert_id": "SecurityAlert", "notable_id": "SplunkNotable", "source_guid": "SplunkNotable",
    "source_event_id": "SecurityEvent", "event_id": "SecurityEvent", "case_id": "SOCCase",
    "detection_id": "DetectionRule", "rule_id": "DetectionRule", "rule_name": "DetectionRule", "search_name": "DetectionRule",
    "ticket": "Ticket", "ticket_id": "Ticket", "jira_key": "Ticket", "change_ticket": "Ticket",
    "mitre_attack": "MITRETechnique", "mitre_techniques": "MITRETechnique", "technique_id": "MITRETechnique",
    "file_hash": "Indicator", "hash": "Indicator", "sha256": "Indicator", "sha1": "Indicator", "md5": "Indicator",
    "domain": "Indicator", "fqdn": "Indicator", "url": "Indicator",
    "process": "Indicator", "process_name": "Indicator", "image": "Indicator", "process_path": "Indicator",
    "file_path": "Indicator", "path": "Indicator",
}

UNSTRUCTURED_FIELDS = {
    "title", "description", "summary", "analyst_note", "analyst_notes", "report_text", "message",
}

SKIP_REGEX_FIELDS = {
    "spl", "rule_spl", "macro_definitions", "macro_definition", "investigation_hint",
    "description_template", "title_template",
}


SOURCE_ADDRESS_FIELDS = {"src_ip", "source_ip", "clientip"}
DESTINATION_ADDRESS_FIELDS = {"dst_ip", "dest_ip", "destination_ip"}
SOURCE_HOST_FIELDS = {"src_host", "source_host"}
DESTINATION_HOST_FIELDS = {"dst_host", "dest_host", "destination_host", "dest"}
SOURCE_ENDPOINT_FIELDS = {"src_endpoint", "source_endpoint"}
DESTINATION_ENDPOINT_FIELDS = {"dst_endpoint", "dest_endpoint", "destination_endpoint"}


def observation_role(entity_type: str, path: str, method: str) -> str:
    fields = path.casefold().split(".")
    leaf = fields[-1]
    if "iocs" in fields or entity_type == "Indicator":
        return "indicator"
    if method == "validated_regex":
        return "technique" if entity_type == "MITRETechnique" else "mention"
    if entity_type == "IPAddress":
        if leaf in SOURCE_ADDRESS_FIELDS or SOURCE_ENDPOINT_FIELDS.intersection(fields[:-1]):
            return "source_address"
        if leaf in DESTINATION_ADDRESS_FIELDS or DESTINATION_ENDPOINT_FIELDS.intersection(fields[:-1]):
            return "destination_address"
        return "address"
    if entity_type == "Host":
        if leaf in SOURCE_HOST_FIELDS or SOURCE_ENDPOINT_FIELDS.intersection(fields[:-1]):
            return "source_host"
        if leaf in DESTINATION_HOST_FIELDS or DESTINATION_ENDPOINT_FIELDS.intersection(fields[:-1]):
            return "destination_host"
        if leaf in {"affected_hosts", "affected_assets"}:
            return "affected_host"
        return "host" if leaf not in {"value", "risk_object", "entity"} else "unspecified"
    if entity_type == "UserAccount" and leaf not in {"value", "risk_object", "entity"}:
        return "user"
    if entity_type == "MITRETechnique":
        return "technique"
    return "unspecified"
