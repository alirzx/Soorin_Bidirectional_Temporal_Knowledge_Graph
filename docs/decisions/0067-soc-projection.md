# 0067 · Keep field evidence on the occurrence and project new SOC statements once

- **Status** Proposed for local qualification, 2026-12-13
- **Related** [Structural and pipeline efficiency](../soorin/STRUCTURAL_PIPELINE_EFFICIENCY_V2.md), schema 114

## Decision

A canonical Splunk record with a matching record-level proof may store generated field evidence on its versioned anchor. Each directed statement retains the emitting evidence IDs. The manifest contains the complete evidence objects. Explicit EvidenceReference entities and derived lifecycle records keep independent graph identity. Generic Statements keep their original representation. Accept either reproducible rendering of the same frozen receipt for verification. Both hashes include the original source checksum. Never rewrite a bound V1 document just to compact it.

Keep the canonical destination predicate and the exact source-field provenance intact. Administrators can add one reviewed event signature from security records to IP addresses. A KB without that signature retains the open statement. A reported or unspecified address has different semantics. Inferring the destination from the absence of a source would introduce false evidence.

For curated Statements, let the durable date job check the document's bindings after resolving dates. Only an unprojected first version with no implication rules and no shared open statements can take the append path. Use the existing KB transaction lock, due-statement query, evidence copy, reconciliation and post-commit wake. Repeat the checks on retry. Route ambiguity, changes and revisions through the full projection. A full pass must attach current citations even when the open fact already has a typed source. The V1 chain could defer a revision indefinitely in that case.

## Consequences

The statement and lexical corpus become smaller. Readers that depended on generated support-node IDs for new field observations must use the manifest. Existing historical nodes remain readable. The older server cannot prove new compact document hashes. A rollback after writes needs a compatible reader or a coordinated pre-cutover restore and outbox reconciliation. Do not silently drop newly admitted work.

Keep per-chunk vectors. A reference table would affect temporal filtering, index ownership, model fingerprints and deletion. The short fixture saved more storage outside the vector column. Keep one semantic item per ledger lease until batching has an independently tested per-item recovery protocol. Retain source-scoped fencing and the timer fallback.
