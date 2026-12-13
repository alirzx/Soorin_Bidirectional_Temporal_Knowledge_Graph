"""Synthetic fixtures and offline CPU measurements. Never accepts production data."""
import argparse
import json
import resource
import time
from concurrent.futures import ThreadPoolExecutor


def corpus(count):
    for i in range(count):
        row = dict(alert_row_id=f"synthetic-ke-{i}", event_time="2026-11-01T10:00:00Z",
                   source_revision_id="rev-a", title="Synthetic authentication failure",
                   src_ip=f"192.0.2.{1+i%4}", dest_ip="198.51.100.2")
        if i % 4:
            row.update(host="alpha.example", user="synthetic", severity="high")
        if i % 4 == 2:
            row.update(title="Synthetic access anomaly " + "example " * 22)
        if i % 4 == 3:
            row.update(host=f"beta-{i}.example")
        yield {"profile": "agentic-soc.splunk-curated.v1", "record": row}


def measure(role):
    from soorin.services.cpu_models import Engine
    start = time.monotonic()
    engine = Engine(role, "/model" if role == "embedding" else "/ner")
    engine.load()
    print(json.dumps(dict(model=engine.name, load_s=time.monotonic()-start)), flush=True)
    sample = "Malware was reported on host alpha.example after an authentication failure."
    for size in ([1, 2, 4, 8, 16] if role == "embedding" else [1]):
        for kind, text in [("entity", "soorin:host:" + "a"*64), ("compact", sample),
                           ("long", sample*30), ("duplicate", sample)]:
            if role == "ner" and kind in ("entity", "duplicate"):
                continue
            rows = [text if kind == "duplicate" else f"{i} {text}" for i in range(size)]
            def infer(_):
                if role == "ner":
                    return len(engine.infer("/ner", {"text": text})["proposals"])
                return len(engine.infer("/v1/embeddings", {"input": rows})["data"])
            for concurrency in ([1, 2] if size == 1 else [1]):
                with ThreadPoolExecutor(max_workers=concurrency) as executor:
                    cpu, wall = time.process_time(), time.monotonic()
                    results = list(executor.map(infer, range(2*concurrency)))
                    print(json.dumps(dict(size=size, kind=kind, clients=concurrency, outputs=results,
                                          elapsed_s=time.monotonic()-wall, cpu_s=time.process_time()-cpu,
                                          maxrss_kib=resource.getrusage(resource.RUSAGE_SELF).ru_maxrss,
                                          stats=engine.snapshot())), flush=True)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("mode", choices=("embedding", "ner", "corpus"))
    cli.add_argument("--count", type=int, default=16)
    args = cli.parse_args()
    if args.mode == "corpus":
        if not 1 <= args.count <= 1000:
            cli.error("count must be 1..1000")
        for record in corpus(args.count):
            print(json.dumps(record))
    else:
        measure(args.mode)
