"""Field-aware deterministic SOC extraction.

Structured source fields always win. Regex enrichment is limited to explicitly
unstructured fields and never scans SPL, macro definitions, or timestamps.
"""

from __future__ import annotations

from dataclasses import dataclass
import ipaddress
import re
from typing import Any, Iterable, Mapping

from soorin.identity.normalization import IdentityNormalizationError, normalize_entity_value, normalize_hostname, normalize_principal, normalize_text
from soorin.contracts.storage_policy import bounded_source_name, safe_uri
from .soc_entities import (
    DESTINATION_ENDPOINT_FIELDS, FIELD_TYPES, SKIP_REGEX_FIELDS, SOURCE_ENDPOINT_FIELDS,
    UNSTRUCTURED_FIELDS, observation_role,
)

MITRE_RE = re.compile(r"\bT\d{4}(?:\.\d{3})?\b", re.IGNORECASE)
HASH_RE = re.compile(r"\b(?:[0-9a-fA-F]{64}|[0-9a-fA-F]{40}|[0-9a-fA-F]{32})\b")
IP_TOKEN_RE = re.compile(r"(?<![\w:])(?:(?:\d{1,3}\.){3}\d{1,3}|[0-9a-fA-F]*:[0-9a-fA-F:]+)(?![\w:])")
URL_RE = re.compile(r"\bhttps?://[^\s<>\"']+", re.IGNORECASE)
WINDOWS_PRINCIPAL_RE = re.compile(r"\b[A-Za-z0-9_.-]{1,64}\\[A-Za-z0-9_.@$-]{1,128}\b")
TICKET_RE = re.compile(r"\b(?:INC|CASE|SOC|CHG|JIRA)-[A-Z0-9-]{2,64}\b", re.IGNORECASE)
WINDOWS_PATH_RE = re.compile(r"(?<!\w)[A-Za-z]:\\(?:[^\s<>:\"/\\|?*]+\\)*[^\s<>:\"/\\|?*]+")
POSIX_PATH_RE = re.compile(r"(?<!\w)/(?:[A-Za-z0-9._-]+/)+[A-Za-z0-9._-]+")
DOMAIN_RE = re.compile(r"\b(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}\b", re.IGNORECASE)


@dataclass(frozen=True, slots=True)
class ExtractionResult:
    entity_type: str
    normalized_value: str
    source_field: str
    source_record_reference: str
    confidence_category: str
    extraction_method: str
    timestamp_context: str | None
    provenance: Mapping[str, str]
    original_value: str
    semantic_role: str


@dataclass(frozen=True, slots=True)
class ExtractionBatch:
    entities: tuple[ExtractionResult, ...]
    errors: tuple[str, ...] = ()


def _flatten(data: Mapping[str, Any], prefix: str = "", depth: int = 0) -> Iterable[tuple[str, Any]]:
    if depth > 32:
        raise ValueError("extraction_nesting_limit")
    for key, value in data.items():
        path = f"{prefix}.{key}" if prefix else str(key)
        if isinstance(value, Mapping):
            yield from _flatten(value, path, depth + 1)
        elif isinstance(value, (list, tuple)):
            scalars = []
            def sequence(items, indexed_path, level):
                if level > 32:
                    raise ValueError("extraction_nesting_limit")
                for index, item in enumerate(items):
                    item_path = f"{indexed_path}.{index}"
                    if isinstance(item, Mapping):
                        yield from _flatten(item, item_path, level + 1)
                    elif isinstance(item, (list, tuple)):
                        yield from sequence(item, item_path, level + 1)
                    else:
                        scalars.append(item)
            yield from sequence(value, path, depth + 1)
            if scalars:
                yield path, scalars
        else:
            yield path, value


def _context(data: Mapping[str, Any], field: str) -> Mapping[str, Any]:
    current = data
    for part in field.split(".")[:-1]:
        if isinstance(current, Mapping):
            current = current.get(part, {})
        elif isinstance(current, (list, tuple)) and part.isdigit() and int(part) < len(current):
            current = current[int(part)]
        else:
            return {}
    return current if isinstance(current, Mapping) else {}


def _values(value: Any) -> Iterable[str]:
    if isinstance(value, str):
        if value.strip():
            yield value.strip()
    elif isinstance(value, (int, float)) and not isinstance(value, bool):
        yield str(value)
    elif isinstance(value, (list, tuple, set)):
        for item in value:
            yield from _values(item)


def _normalize(entity_type: str, raw: str, field: str) -> str:
    leaf = field.rsplit(".", 1)[-1].casefold()
    if entity_type == "Indicator":
        if leaf in {"domain", "fqdn"}:
            return normalize_hostname(raw)
        if leaf == "url":
            url = safe_uri(raw, schemes=("http", "https"))
            if not url:
                raise IdentityNormalizationError("invalid or sensitive URL")
            return url
        if leaf in {"sha256", "sha1", "md5", "hash", "file_hash"}:
            value = raw.casefold()
            lengths = {"sha256": 64, "sha1": 40, "md5": 32}
            if (leaf in lengths and len(value) != lengths[leaf]) or not re.fullmatch(r"[0-9a-f]{32}|[0-9a-f]{40}|[0-9a-f]{64}", value):
                raise IdentityNormalizationError("invalid file hash")
            return value
        return normalize_text(raw)
    return normalize_entity_value(entity_type, raw)


def extract_entities(
    data: Mapping[str, Any], *, source_record_reference: str,
    timestamp_context: str | None = None, include_unstructured: bool = True,
) -> ExtractionBatch:
    found: dict[tuple[str, str, str], ExtractionResult] = {}
    errors: list[str] = []

    def add(entity_type: str, raw: str, field: str, method: str, confidence: str, *, normalization_field: str | None = None) -> None:
        try:
            effective_field = normalization_field or field
            is_url = effective_field.rsplit(".", 1)[-1].casefold() == "url"
            if not is_url and not bounded_source_name(raw):
                raise IdentityNormalizationError("invalid or sensitive entity value")
            normalized = _normalize(entity_type, raw, effective_field)
        except (IdentityNormalizationError, ValueError) as exc:
            errors.append(f"{field}: {exc}")
            return
        # An address in two fields may belong to two network scopes. Preserve
        # field provenance until the normalizer has resolved scope.
        if method == "validated_regex" and any(kind == entity_type and value == normalized for kind, value, _ in found):
            return
        key = entity_type, normalized, field
        found.setdefault(key, ExtractionResult(
            entity_type=entity_type,
            normalized_value=normalized,
            source_field=field,
            source_record_reference=source_record_reference,
            confidence_category=confidence,
            extraction_method=method,
            timestamp_context=timestamp_context,
            provenance={"source_field": field, "record": source_record_reference},
            original_value=normalized if is_url else raw,
            semantic_role=observation_role(entity_type, field, method),
        ))

    flattened = list(_flatten(data))
    for field, value in flattened:
        leaf = field.rsplit(".", 1)[-1].casefold()
        entity_type = FIELD_TYPES.get(leaf)
        parts = field.casefold().split(".")
        if leaf in {"ip", "address"} and (SOURCE_ENDPOINT_FIELDS | DESTINATION_ENDPOINT_FIELDS).intersection(parts[:-1]):
            entity_type = "IPAddress"
        # Agentic_SOC fusion persists explicit {type,value} objects. Only the
        # reviewed containers and exact type vocabulary select a type.
        if leaf == 'value' and len(parts) >= 3 and parts[-3] in {'entities', 'iocs'}:
            hint = str(_context(data, field).get('type') or '').casefold()
            supported = ({'host':('Host','hostname'), 'user':('UserAccount','username'),
                          'ip':('IPAddress','src_ip')} if parts[-3] == 'entities' else
                         {'ip':('IPAddress','src_ip'), 'hash':('Indicator','hash'),
                          'domain':('Indicator','domain'), 'url':('Indicator','url')})
            kind = supported.get(hint)
            if kind is None:
                errors.append(f'{field}: unsupported_typed_value')
            else:
                for raw in _values(value):
                    add(kind[0],raw,field,'structured_field','observed',normalization_field=kind[1])
            continue
        if entity_type:
            for raw in _values(value):
                # ``entity`` and ``risk_object`` types are context sensitive.
                context_type = entity_type
                context = _context(data, field)
                if leaf in {"entity", "risk_object"}:
                    hint_field = "entity_type" if leaf == "entity" else "risk_object_type"
                    hinted = str(context.get(hint_field) or "").casefold()
                    hints = {"system": "Host", "host": "Host", "device": "Host",
                             "ip": "IPAddress", "ip_address": "IPAddress", "ipaddress": "IPAddress",
                             "user": "UserAccount", "account": "UserAccount", "useraccount": "UserAccount"}
                    context_type = hints.get(hinted)
                    if context_type is None:
                        errors.append(f"{field}: unknown_or_missing_entity_type_hint")
                        continue
                add(context_type, raw, field, "structured_field", "observed")

    if include_unstructured:
        for field, value in flattened:
            leaf = field.rsplit(".", 1)[-1].casefold()
            if leaf in SKIP_REGEX_FIELDS or leaf not in UNSTRUCTURED_FIELDS:
                continue
            for text in _values(value):
                prose = URL_RE.sub(" ", text)
                if prose.strip() and not bounded_source_name(prose, limit=4096):
                    continue
                for match in MITRE_RE.findall(prose):
                    add("MITRETechnique", match, field, "validated_regex", "reported")
                for match in URL_RE.findall(text):
                    add("Indicator", match.rstrip(".,;)"), field, "validated_regex", "reported", normalization_field="url")
                # URL query strings and credentials must never be scanned as
                # standalone hash, path or principal evidence.
                text = prose
                for match in HASH_RE.findall(text):
                    add("Indicator", match, field, "validated_regex", "reported", normalization_field="file_hash")
                for match in WINDOWS_PRINCIPAL_RE.findall(text):
                    add("UserAccount", match, field, "validated_regex", "reported")
                for match in TICKET_RE.findall(text):
                    add("Ticket", match.upper(), field, "validated_regex", "reported")
                for match in WINDOWS_PATH_RE.findall(text):
                    add("Indicator", match, field, "validated_regex", "reported", normalization_field="file_path")
                for match in POSIX_PATH_RE.findall(text):
                    add("Indicator", match, field, "validated_regex", "reported", normalization_field="file_path")
                for match in IP_TOKEN_RE.findall(text):
                    try:
                        ipaddress.ip_address(match.strip("[]"))
                    except ValueError:
                        continue
                    add("IPAddress", match, field, "validated_regex", "reported")
                # Domains already inside a URL are harmlessly deduplicated by value.
                for match in DOMAIN_RE.findall(text):
                    add("Indicator", match, field, "validated_regex", "reported", normalization_field="domain")
    return ExtractionBatch(tuple(found.values()), tuple(errors))
