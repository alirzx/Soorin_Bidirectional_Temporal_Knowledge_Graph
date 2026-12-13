"""Loopback HTTP client for the isolated structural_pipeline_http test only."""
import concurrent.futures as futures
import http.client
import json
import os
import sys
import time

from soorin.ops.pipeline_corpus import generate


def emit(*fields):
    # The Rust worker writes its own events to this pipe concurrently.
    os.write(1, (" ".join(map(str, fields)) + "\n").encode("ascii"))


def main():
    conf = json.load(sys.stdin)
    access = conf["access"]
    mix = os.environ.get("SOORIN_QA_MIX", "both" if conf["real"] else "ingest")
    if mix not in {"both", "ingest", "ner", "search", "ner_outage"} or (not conf["real"] and mix != "ingest"):
        raise ValueError("invalid QA mix")
    reviews = mix in {"both", "ner", "ner_outage"}
    searches = mix in {"both", "search"}
    count = int(os.environ["SOORIN_QA_COUNT"])
    rate = int(os.environ["SOORIN_QA_PER_HOUR"])
    if not 1 <= count <= 5000 or rate not in (100, 1000, 3000, 5000):
        raise ValueError("invalid QA schedule")

    def request(scope, path, body, *, reader=False, review=False, deny=False):
        token = scope["read" if reader else "push"]
        headers = {"Authorization": "Bearer " + token, "Content-Type": "application/json"}
        if review:
            headers["X-Soorin-Ner-Review"] = "1"
        client = http.client.HTTPConnection("127.0.0.1", int(conf["port"]), timeout=36)
        try:
            client.request("POST", "/api/v1/" + path, json.dumps(body).encode(), headers)
            response = client.getresponse()
            if deny:
                if response.status not in (401, 403, 404):
                    raise RuntimeError("cross-scope check failed")
                return
            if response.status != 200:
                raise RuntimeError(f"unexpected HTTP {response.status}")
            return json.loads(response.read(2**21))
        finally:
            client.close()

    def base(scope):
        return f"sources/{scope['source']}/soc/"

    def review(scope, body):
        result = request(scope, base(scope)+"preview", body, review=True)
        emit("QA_NER", result["ner_status"], len(result["ner_proposals"]))
        expected = ("unavailable",) if mix == "ner_outage" else ("review_only", "no_candidates")
        if result["ner_status"] not in expected:
            raise RuntimeError("NER review failed")

    def search(scope):
        start = time.monotonic()
        result = request(scope, f"kbs/{scope['kb']}/search", {"q":"Synthetic login anomaly","top_k":4}, reader=True)
        emit("QA_SEARCH", result["retrieval"]["reranker_status"], time.monotonic()-start)
        if result["retrieval"]["reranker_status"] != "complete" or not result["retrieval"]["returned"]:
            raise RuntimeError("retrieval incomplete")

    def upload(i, item, due):
        scope = access[item["scope"]]
        body = item["body"]
        path = base(scope) + "ingest"
        started = time.monotonic()
        receipt = request(scope, path, body)["receipt_id"]
        emit("QA_ADMIT", i, started-due, time.monotonic()-started, receipt)
        if item["replay"]:
            if request(scope, path, body)["receipt_id"] != receipt:
                raise RuntimeError("replay changed identity")
            emit("QA_REPLAY", i)
        if item["revision"]:
            row = dict(body["record"], title="Updated synthetic anomaly", source_revision_id="rev-b",
                       source_updated_at="2026-11-01T10:02:00Z")
            updated = request(scope, path, dict(body, record=row))["receipt_id"]
            if updated == receipt:
                raise RuntimeError("revision collapsed")
            receipt = updated
            emit("QA_REVISION", i, updated)
        return scope, receipt, item["expect"]["alert"]

    request(access[1], base(access[0])+"preview", next(generate(1))["body"], deny=True)
    records = list(generate(count))
    start = time.monotonic()
    pressure = 0
    work = []
    optional = []
    with futures.ThreadPoolExecutor(2) as lane, futures.ThreadPoolExecutor(2) as aux:
        for i, item in enumerate(records):
            due = start + i*3600/rate
            time.sleep(max(0, due-time.monotonic()))
            with open("/proc/meminfo", encoding="ascii") as info:
                available = next(int(line.split()[1]) for line in info if line.startswith("MemAvailable:"))
            pressure = pressure + 1 if available < 1024*1024 else 0
            if pressure >= 5:
                raise RuntimeError("host memory guard")
            for job in work[-2:] + optional[-2:]:
                if job.done():
                    job.result()
            if len(optional) >= 2 and not optional[-2].done():
                raise RuntimeError("optional lane saturated")
            if len(work) >= 2 and not work[-2].done():
                raise RuntimeError("admission lane saturated")
            work.append(lane.submit(upload, i, item, due))
            if reviews and item["preview"]:
                optional.append(aux.submit(review, access[item["scope"]], item["body"]))
            if searches and i % 200 == 12:
                optional.append(aux.submit(search, access[0]))
        time.sleep(max(0, start+count*3600/rate-time.monotonic()))
        emit("QA_WINDOW", count, time.monotonic()-start)
        for job in optional:
            job.result()
        pending = [job.result() for job in work]
    if len({r for _, r, _ in pending}) != count:
        raise RuntimeError("receipt collision")
    if searches and count < 13:
        search(access[0])
    deadline = time.monotonic()+120
    roots = set()
    while pending:
        again = []
        for scope, receipt, alert in pending:
            query = dict(tenant_id=scope["tenant"], source_system="splunk", source_instance="splunk-e2e",
                         source_id=scope["source"], alert_id=alert, receipt_id=receipt)
            path = f"kbs/{scope['kb']}/knowledge/readiness"
            if not roots:
                request(access[1] if scope is access[0] else access[0], path, query, reader=True, deny=True)
            result = request(scope, path, query, reader=True)
            if (result["knowledge_base_id"],result["receipt_id"],result["source_id"],result["tenant_id"]) != (
                    scope["kb"],receipt,scope["source"],scope["tenant"]):
                raise RuntimeError("incorrect readiness scope")
            if result["graph_ready"] and result["semantic_index_ready"]:
                root = result["root_id"]
                if not root or root in roots:
                    raise RuntimeError("missing or duplicate occurrence root")
                roots.add(root)
            else:
                again.append((scope,receipt,alert))
        pending = again
        emit("QA_VERIFIED",len(roots),len(pending),time.monotonic()-start)
        if pending:
            if time.monotonic() > deadline:
                raise RuntimeError("readiness deadline")
            time.sleep(2)


if __name__ == "__main__":
    main()
