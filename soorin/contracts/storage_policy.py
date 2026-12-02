"""Source-side minimization before checksum creation; not a DLP classifier."""
from __future__ import annotations
from collections.abc import Mapping
import re
from urllib.parse import unquote, urlsplit, urlunsplit

SENSITIVE_KEYS = frozenset({'_raw', 'raw', 'raw_record', 'raw_payload', 'message', 'log', 'logs',
                           'password', 'passwd', 'secret', 'token', 'access_token', 'api_key',
                           'authorization', 'cookie', 'credentials', 'prompt', 'response'})


def minimize(value):
    if isinstance(value, Mapping):
        return {key: minimize(item) for key, item in value.items()
                if str(key).lower() not in SENSITIVE_KEYS}
    if isinstance(value, (list, tuple)):
        return [minimize(item) for item in value]
    return value


_CREDENTIAL = re.compile(
    r"(?i)\b(?:password|passwd|secret|(?:access[_ -]?)?token|api[_ -]?key|"
    r"authorization|cookie|credentials)\s*[:=]\s*\S|"
    r"\bBearer\s+[A-Za-z0-9._~+/-]+|\b(?:sk-[a-z0-9_-]{12,}|gh[pousr]_[a-z0-9]{12,}"
    r"|AKIA[A-Z0-9]{16}|eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+)\b"
)


def bounded_source_name(value: str | None, *, limit: int = 256) -> str | None:
    if not value or len(value) > limit or any(ord(char) < 32 or ord(char) == 127 for char in value):
        return None
    if _CREDENTIAL.search(value) or "://" in value:
        return None
    return " ".join(value.split()) or None


def safe_uri(value: str | None, *, schemes: tuple[str, ...]) -> str | None:
    if not value or len(value) > 512 or any(char.isspace() for char in value):
        return None
    try:
        parts = urlsplit(value)
        if parts.scheme not in schemes or not parts.hostname or parts.username is not None:
            return None
        if _CREDENTIAL.search(unquote(parts.path)) or _CREDENTIAL.search(unquote(parts.netloc)):
            return None
        return urlunsplit((parts.scheme, parts.netloc, parts.path, "", ""))
    except ValueError:
        return None
