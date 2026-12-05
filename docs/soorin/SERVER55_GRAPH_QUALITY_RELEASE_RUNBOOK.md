# Server 55 graph quality release runbook

This is the future operator procedure. Use the approved change window and quote the exact reviewed TKG and SOC revisions in the release record.

This page retains the Graph Quality release history. For the coordinated polish release, verify the approved exact revision pair in its release record and use Agentic SOC's `docs/architecture/tkg-server55-release.md` for the current cutover, aggregate preflight and migration 100. TKG's native Graph APIs and database schema carry forward.

## Order and image matrix

1. Complete local fresh and preserve-mode acceptance and review the exact feature CI runs.
2. Approve the merge through the repository's normal protection. Verify the resulting release commit is the intended candidate.
3. Inventory and preflight Server 55 before changing either application.
4. Upgrade TKG and verify graph and receipt behavior on the preserved CAO and Demo KBs.
5. Approve the SOC producer follow-up separately. Upgrade the compatible SOC application and exercise the complete integrated flow.

| Component | Action after approval |
| --- | --- |
| TKG application and web assets | Build the new app image with the canonical source runner. Its revision label must match the candidate. Keep the prior app image and its matching configuration. |
| TKG PostgreSQL | Preserve the inventory-confirmed PGDATA volume, runtime and migration roles, and the 110-entry SQLx migration ledger. The graph-quality branch adds no migrations. Check actual versions and checksums from the deployed baseline before cutover. |
| TKG embedding and reranker | Reuse the existing qualified CPU image if image labels, worker entrypoints, artifact revision and read-only cache hashes match. The historical reusable revision is `568b3aa7cd9497cb598506dc841f5b809b8483ca`. Verify the actual local image first. |
| Optional TKG NER | Validate its separate worker profile and pinned cache offline before acceptance. Keep the existing worker topology unless the rollout explicitly enables it. |
| SOC API and jobs | Rebuild the API image and workers that use it for the pinned target and any approved producer patch. The reviewed diff from `ab5b20ad` to `bc12f7c7` modifies the TKG worker, derived delivery, receipt reconciliation and API surfaces. |
| SOC console | Rebuild the web image if the approved release includes the changed console pages and assets. Review its actual source diff and service definition before selecting an image. |
| SOC database | Review the pending SQL files `096_institutional_memory_id_default.sql`, `097_run_usage.sql` and `098_tkg_derived_knowledge.sql`. Verify the applied ledger and required restricted role grants. Apply via the established migration runner only after backup and review. Preserve PostgreSQL, Redis, Kafka and ZooKeeper state. |

## Inventory, backup and preflight

- Record the actual Docker context, project, component images and digests, ports, network ownership, existing volume mounts, roles, and backup space. Verify compatibility against the expected topology using [source deployment](SOURCE_DEPLOYMENT.md).
- Preserve TKG CAO and Demo KBs, source and tenant bindings, credentials, the key registry, entity UUIDs, aliases, facts, receipts, evidence, and temporal history. Preserve the PostgreSQL data volume, application data and signing/encryption keys as a matched restore set.
- Preserve SOC alerts, Cases, Triage and investigation runs, TKG outbox, reconciliation cursors, connector configuration, tenant credentials, and all current data volumes. Preserve `aisoc-tkg` and `aisoc-privacy` as separate networks and keep the DLP configuration in place.
- Quiesce writers and take verified matched PostgreSQL and app-data snapshots. Test restore on a separate project. Record the approved recovery point and compatible previous image and configuration.
- Set `SOORIN_VOLUME_MODE=preserve` in the protected configuration and select the explicitly inventoried volumes. Use `scripts/source_deploy.py config`, `images` and `preflight` with the existing project and private env file. Image, volume, role, migration, key, or network mismatches block cutover.

## Cutover and rollback

Use the app-only upgrade when the topology and model roles are already compatible. Verify health, worker queue, migration status, exact tenant resolution, case and triage receipts, title and alias search, current and historical graphs, and representative citation and receipt document versions across both KBs. Validate each enabled inference role on approved artifacts and records. Run the separate SOC reader, ingest and reconciliation probes after the SOC upgrade.

If a checkpoint fails, stop new writes and capture protected logs and IDs. Roll back to the approved image and matching config when the database remains compatible. If the schema or data is incompatible, restore the matched PostgreSQL, app-data and key snapshots under the approved recovery procedure. Resume writers only after both KBs and receipt reconciliation pass. Reconcile postponed deliveries via the existing idempotent outbox. Use the [offline audit](SOC_GRAPH_QUALITY_SEARCH_V1.md#existing-graphs-and-offline-audit) to prepare future evidence-based historical corrections.
