"""Opt-in loopback QA with the SOC API and Agents virtual environments.

Run via structural_pipeline_http, never read a deployment binding. Requires a
fresh, migrated SOC database named soc_pipeline_qa on the same local cluster.
"""
import asyncio
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from urllib.parse import urlsplit
from uuid import UUID, uuid4

import asyncpg
import httpx


def database():
    target = urlsplit(os.environ["UTOPIA_DATABASE_URL"])
    if (target.hostname != "127.0.0.1" or target.path != "/soorin_pipeline_qa"
            or target.query or target.fragment or not target.port):
        raise ValueError("explicit local TKG QA connection required")
    return target._replace(path="/soc_pipeline_qa").geturl()


def client(port):
    # Map only the internal service origin to the test's ephemeral Axum listener.
    async def route(request):
        if (request.url.scheme, request.url.host, request.url.port) != ("http", "soorin-tkg", 1516):
            raise ValueError("unexpected QA origin")
        request.url = request.url.copy_with(host="127.0.0.1", port=port)

    return httpx.AsyncClient(trust_env=False, event_hooks={"request": [route]}, timeout=10)


async def deliver_all(conf, directory):
    from app.services.tkg.reconcile import Settings, reconcile_batch
    from app.services.tkg.worker import deliver

    async with asyncpg.create_pool(database(), min_size=1, max_size=2) as pool, client(conf["port"]) as http:
        async with pool.acquire() as db, db.transaction():
            if await db.fetchval("SELECT EXISTS(SELECT FROM workspace_tkg_bindings)"):
                raise RuntimeError("fresh SOC QA database required")
            for access in conf["access"]:
                tenant, connector, binding, alert = (uuid4() for _ in range(4))
                await db.execute("INSERT INTO tenants(id,name,slug) VALUES($1,'Synthetic',$2)", tenant, str(tenant))
                await db.execute("""INSERT INTO connectors(id,tenant_id,name,connector_type)
                    VALUES($1,$2,'Synthetic','splunk')""", connector, tenant)
                await db.execute("""INSERT INTO workspace_tkg_bindings
                    (id,tenant_id,instance,kb_id,source_id,tkg_tenant,source_system,source_instance,
                     connector_id,enabled,auto_ingest)
                    VALUES($1,$2,'localqa',$3,$4,$5,'splunk','splunk-e2e',$6,true,true)""",
                    binding, tenant, UUID(access["kb"]), UUID(access["source"]), access["tenant"], connector)
                for role, key in (("reader", "read"), ("ingest", "push"), ("diagnostics", "status")):
                    path = directory / role / str(tenant) / str(binding)
                    path.parent.mkdir(parents=True)
                    path.write_text(access[key])
                body = dict(alert_id="synthetic-notable", event_time="2026-11-01T10:00:00Z",
                            rule_name="Synthetic alert", src_ip="192.0.2.123", dest_ip="198.51.100.45")
                await db.execute("""INSERT INTO alerts(id,tenant_id,connector_id,connector_type,title,status,llm_payload)
                    VALUES($1,$2,$3,'splunk','Synthetic','closed',$4)""", alert, tenant, connector, json.dumps(body))
        async with pool.acquire() as db:
            for _ in conf["access"]:
                if not await deliver(db, http):
                    raise RuntimeError("missing outbox work")
        for _ in range(20):
            await reconcile_batch(pool, http, Settings(interval_seconds=1, concurrency=2))
            rows = await pool.fetch("SELECT state,payload,payload_hash,reconcile_fence,error_code FROM tkg_alert_deliveries")
            if len(rows) == 2 and all(r["state"] == "bound" for r in rows):
                if any(not r["reconcile_fence"] or hashlib.sha256(r["payload"]).hexdigest() != r["payload_hash"]
                       for r in rows):
                    raise RuntimeError("reconciliation or frozen payload mismatch")
                print("QA_SOC outbox=2 submitted=2 reconciled=2")
                return
            await asyncio.sleep(1)
        raise RuntimeError([(r["state"], r["error_code"]) for r in rows])


async def verify(port):
    from app.coordinator.readiness import Coverage, decide, validate
    from app.integrations.tkg.binding import Binding
    from app.integrations.tkg.tools import Limits, Session

    async with asyncpg.create_pool(database(), min_size=1, max_size=2) as pool, client(port) as http:
        rows = await pool.fetch("""SELECT b.*,d.alert_row_id,d.receipt_id FROM workspace_tkg_bindings b
            JOIN tkg_alert_deliveries d ON (b.id,b.tenant_id)=(d.binding_id,d.tenant_id) WHERE d.state='bound'""")
        roots = set()
        for row in rows:
            binding = Binding.from_row(row, row["tenant_id"])
            session = Session(pool, http, binding.tenant_id, row["alert_row_id"], binding.connector_id, [binding], Limits())
            response = await session.post(binding, "knowledge/readiness", dict(
                tenant_id=binding.tkg_tenant, source_system=binding.source_system, source_instance=binding.source_instance,
                source_id=str(binding.source_id), alert_id=str(row["alert_row_id"]), receipt_id=str(row["receipt_id"])))
            state, root = validate(response, binding, row["receipt_id"])
            if not root or decide(Coverage(state), False, False) != "running":
                raise RuntimeError("coordinator gate did not open")
            result, = await session.execute("resolve_entity", {})
            if result["status"] != "resolved" or result["data"]["candidates"][0]["entity_id"] != str(root[-1]):
                raise RuntimeError("Recon root mismatch")
            roots.add(root[-1])
        if len(roots) != 2:
            raise RuntimeError("workspace identity collision")
        print("QA_SOC ready=2 recon_resolved=2")


if __name__ == "__main__":
    if len(sys.argv) == 2:
        asyncio.run(verify(int(sys.argv[1])))
    else:
        config = json.load(sys.stdin)
        with tempfile.TemporaryDirectory() as secrets:
            os.environ["AISOC_TKG_SECRET_DIR"] = secrets
            os.environ["AISOC_TKG_ORIGIN_LOCALQA"] = "http://soorin-tkg:1516"
            asyncio.run(deliver_all(config, Path(secrets)))
            subprocess.run([os.environ["SOORIN_QA_AGENTS_PYTHON"], __file__, str(config["port"])],
                           env=dict(os.environ, PYTHONPATH=os.environ["SOORIN_QA_AGENTS_ROOT"]),
                           check=True, timeout=30)
