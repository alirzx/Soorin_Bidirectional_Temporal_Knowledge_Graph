# Soorin SOC ontology v1

The ontology source is [`soorin/ontology/soc_ontology_v1.yaml`](../../soorin/ontology/soc_ontology_v1.yaml), a JSON-compatible YAML document so the Python validator has no external YAML dependency.

It declares **17 entity classes and 15 relation classes** with keys, descriptions, domain/range, temporal semantics, cardinality, inverse, expected provenance and confidence policies. **Declaration is not proof of runtime enforcement**: Utopia stores supported ontology fields; several Soorin policy fields are conventions requiring separate validation.

## Guarded importer: offline-tested, live verification pending

[`soorin/ontology/importer.py`](../../soorin/ontology/importer.py) implements validate, preview, authenticated create-only apply and post-apply verification. Tests use a fake API. It has **not** been tested against a live isolated Utopia KB.

Inspect current source and CLI help first:

```bash
python3 -m soorin.ontology.importer --help
```

Current CLI usage is:

```text
python3 -m soorin.ontology.importer \
  --base-url http://127.0.0.1:2516 \
  --kb-id '<isolated-test-kb-uuid>' \
  --token-env UTOPIA_ACCESS_TOKEN
```

Set the named variable from an approved secret source, or add `--prompt-token` to read it without echo. Never paste a token into a command line, shell history, report, or CI log.

The `--apply` flag performs writes; leave it off for preview. Never run against the existing `Soorin SOC Lab` during automatic testing. An isolated test KB and authenticated role are required.

## Model and provenance semantics

- `CORRELATED_WITH` represents correlation, never entity identity.
- `DETECTED_BY` may contain rule version/configuration time; the current rule configuration is not necessarily fire-time evidence.
- `SUPPORTED_BY` must point to recoverable evidence.
- `HAD_IP` is time- and network-scope-aware.
- `SUPERSEDES` requires an explicit source assertion.
- Embedding similarity and vendor risk scores are ranking/risk signals, not malicious probabilities.

## Enforcement status

| Declaration | Import/runtime status |
|---|---|
| Entity and relation keys, labels, descriptions | Validated locally; create-only importer compares persisted values and refuses conflicts |
| Domain and range | Imported into Utopia and used by signature consistency/errata checks; not a SQL foreign-key gate on every Statements row |
| `temporal` (`event`/`state`) | Imported and used by Utopia world-time and timeline reconciliation |
| `functional` / `inverse_functional` cardinality | Mapped from supported cardinalities and used by Utopia reasoning/temporal conflict handling; “at time” semantics still require live verification |
| Inverse and symmetric relation axioms | Imported into supported Utopia axiom fields and used by reasoning; reciprocal declarations are validated before apply |
| `required_provenance` | Soorin contract/adapter convention and offline assertion; not an ontology API field or universal database constraint |
| `confidence_policy` | Soorin validation/documentation convention; not imported as a Utopia axiom |
| Relation `attributes` | Documented expected qualifiers; not automatically created or required by this importer |

The importer compares every Utopia field it actually projects. A policy-only field cannot conflict at the ontology API because it is not represented there; its enforcement must remain in adapters, acceptance assertions, or a later runtime gate.

## Acceptance before merge

1. Validate ontology declarations and inverse signatures.
2. Refuse conflicts across *all* enforceable relation fields; flag policy-only fields clearly.
3. Preview and apply to a disposable KB using a protected token.
4. Verify persisted entity and relation types via authenticated Utopia API.
5. Ingest a synthetic event, run alignment jobs and verify **typed graph materialization**, not merely an import acknowledgment.

## Native pre-build relation enforcement

Native admission now requires a reviewed relation key/spelling, matching entity
endpoint kinds, the declared domain/range and nonempty resolvable evidence IDs.
The general canonical v1 contract remains usable for historical/proposal tools;
`validate_native_event` is its stricter native admission profile. No ontology or
checksum algorithm was changed. Older queued events that fail the current profile
are retained as `quarantined` with `stored_event_requires_review`.

The normalizer links a ticket through an explicit SOCCase or SecurityAlert.
SplunkNotable is not a valid `tracked_by_ticket` subject. If no allowed subject
exists, the ticket remains an entity and an explicit normalization warning retains
the unmappable association for review. Correlation, MITRE mapping and case links
are attributed assertions; they do not become independently observed facts.

## V2 implementation checkpoint

For the candidate, add --destination-v2 to the importer preview to compare the additional destination_address signature. The V1 vocabulary remains available without the option. Explicit evidence entities keep independent identity. Generated field metadata lives on the versioned occurrence. See the [qualification report](STRUCTURAL_PIPELINE_EFFICIENCY_V2.md).

## V2 representation and extension

The base schema remains 17 entity and 15 relation types. The optional create-only destination extension adds `destination_address` for observed destination IPs, not host ownership. Preview the importer with `--destination-v2` and inspect conflicts before applying to the authorized KB. Existing KBs without the extension retain open destination facts. Generated field-support evidence is attached to the versioned occurrence manifest rather than materialized as a separate node. Explicit evidence entities and historical graph history remain intact. In the paired 16-occurrence control, 72 generated evidence nodes were avoided; stored identities fell from 126 to 54 and directed rows from 240 to 112. These are fixture measurements, not schema deletions or a bulk database compaction. Preserve source, destination, actor, affected asset, MITRE references, rule version, Case membership and scope. See [V2 report](STRUCTURAL_PIPELINE_EFFICIENCY_V2.md).
