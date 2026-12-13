"""Bounded normalization worker for authenticated native HTTP routes.

No database, network, model or durable queue. Source scope comes from the Rust
server, never from the submitted record. Default is a single object. --worker uses one JSON line per request and response.
"""
import json
import sys
try:
    from soorin.contracts.json_input import load_object, MAX_INPUT_BYTES
    from soorin.ops.preview import preview
    from soorin.adapters.soc_derived import CASE_PROFILE, TRIAGE_PROFILE, normalize_derived
except (ImportError, SyntaxError):
    if __name__ == '__main__':
        sys.exit(4)
    raise


class UnsupportedProfile(ValueError):
    pass


MAX_TRANSPORT_BYTES = 2 * MAX_INPUT_BYTES + 16384

PROFILE = 'agentic-soc.splunk-curated.v1'


def normalize(request):
    if set(request) != {'profile', 'record', 'tenant_id', 'source_system', 'source_instance'}:
        raise ValueError('invalid_adapter_envelope')
    if request['source_system'] != 'splunk' or request['profile'] not in (PROFILE, TRIAGE_PROFILE, CASE_PROFILE):
        raise UnsupportedProfile('unsupported_source_profile')
    if not isinstance(request['record'], dict):
        raise ValueError('record_must_be_object')
    if request['profile'] != PROFILE:
        event = normalize_derived(request['profile'], request['record'], tenant_id=request['tenant_id'],
                                  source_instance=request['source_instance'])
        return {'schema_version': 'soorin.ingestion-preview.v1', 'canonical_event': event.to_dict(),
                'warnings': [], 'ner_status': 'disabled', 'ner_proposals': [],
                'persistent_writes': False, 'submission_status': 'NOT RUN'}
    event, result = preview(json.dumps(request['record']), tenant_id=request['tenant_id'],
                            source_instance=request['source_instance'])
    # Extraction warnings can contain invalid source values. HTTP diagnostics
    # expose warning categories only; local CLI preview keeps its own detail.
    result['warnings'] = sorted({w.split(':', 1)[0] for w in result['warnings']})
    return result


def handle(wire):
    try:
        transport = load_object(wire, max_bytes=MAX_TRANSPORT_BYTES)
        if set(transport) != {'scope', 'http_body'} or not isinstance(transport['scope'], dict):
            raise ValueError('invalid_adapter_transport')
        if set(transport['scope']) != {'tenant_id', 'source_system', 'source_instance'}:
            raise ValueError('invalid_adapter_scope')
        public = load_object(transport['http_body'])
        if set(public) != {'profile', 'record'}:
            raise ValueError('invalid_public_envelope')
        result = normalize({**public, **transport['scope']})
        encoded = json.dumps(result, ensure_ascii=False).encode()
        if len(encoded) > MAX_INPUT_BYTES:
            raise ValueError('normalized_output_too_large')
        return encoded
    except UnsupportedProfile:
        sys.exit(3)
    except (ValueError, TypeError, KeyError, RecursionError, AttributeError):
        # Never print exceptions or source values to the app's logs.
        sys.exit(2)


def main():
    if sys.argv[1:] != ["--worker"]:
        sys.stdout.buffer.write(handle(sys.stdin.buffer.read(MAX_TRANSPORT_BYTES + 1)))
        return
    while True:
        wire = sys.stdin.buffer.readline(MAX_TRANSPORT_BYTES + 2)
        if not wire:
            return
        if not wire.endswith(b"\n") or len(wire) > MAX_TRANSPORT_BYTES + 1:
            sys.exit(2)
        # On malformed input terminate the process with the one-shot status.
        # Never echo adapter exceptions, inputs, or data from a previous scope.
        sys.stdout.buffer.write(handle(wire[:-1]) + b"\n")
        sys.stdout.buffer.flush()
        del wire


if __name__ == '__main__':
    main()
