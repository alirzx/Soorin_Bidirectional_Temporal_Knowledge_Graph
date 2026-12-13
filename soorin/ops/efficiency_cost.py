"""Offline synthetic QA only. Replay captured test batches on the pinned CPU engine."""
import json
from pathlib import Path
import resource
import sys
import time

from soorin.services.cpu_models import Engine


def replay(path):
    engine = Engine("embedding", "/model")
    engine.load()
    totals = {}
    for batch in json.loads(Path(path).read_text()):
        windows = [row[i:i+16000] for row in batch for i in range(0, len(row), 16000)
                   if row[i:i+16000].strip()]
        kind = "document" if len(batch) == 1 and (batch[0].startswith("{") or
                                                 batch[0].startswith("SOC ")) else "names"
        group = totals.setdefault(kind, dict(seconds=0, items=0, calls=0, tokens=0))
        for index in range(0, len(windows), 16):
            rows = windows[index:index+16]
            group["tokens"] += sum(min(512, len(ids)) for ids in engine.model.tokenizer(
                rows, verbose=False)["input_ids"])
            start = time.monotonic()
            engine.infer("/v1/embeddings", {"input": rows})
            group["seconds"] += time.monotonic() - start
            group["items"] += len(rows)
            group["calls"] += 1
        print(json.dumps(dict(groups=totals, cpu=time.process_time(),
                              maxrss=resource.getrusage(resource.RUSAGE_SELF).ru_maxrss,
                              stats=engine.snapshot())), flush=True)


def rank(before, after):
    """Fixed 16-row corpus only. Compare exact cosine ranking with known relevance."""
    import numpy as np
    engine = Engine("embedding", "/model")
    engine.load()
    documents = [batch for batch in json.loads(Path(before).read_text()) if batch[0].startswith("{")]
    compact = json.loads(Path(after).read_text())
    if len(documents) != 16 or len(compact) != 7:
        raise ValueError("expected 16 occurrences and 7 unique projections")

    def vector(rows):
        result = engine.infer("/v1/embeddings", {"input": rows})
        mean = np.mean([item["embedding"] for item in result["data"]], axis=0)
        return mean / np.linalg.norm(mean)

    # Relevance follows the fixture generator, independent of model responses.
    queries = [("access anomaly", {2, 6, 10, 14}),
               ("originated from 192.0.2.1", {0, 4, 8, 12}),
               ("authentication failure on alpha.example", {1, 5, 9, 13})]
    queries.extend((f"observed on beta-{i}.example", {i}) for i in [3, 7, 11, 15])
    vectors = [vector([q]) for q, _ in queries]
    for name, batches, indices in [
        ("control", documents, range(16)),
        ("lean", compact, [0, 1, 2, 3, 0, 1, 2, 4, 0, 1, 2, 5, 0, 1, 2, 6]),
    ]:
        matrix = np.array([vector(rows) for rows in batches])[list(indices)]
        hits = []
        for v, (_, relevant) in zip(vectors, queries):
            order = np.argsort(-(matrix @ v), kind="stable")
            hits.append([int(order[0] in relevant), len(set(order[:4]) & relevant)/len(relevant)])
        print(json.dumps(dict(profile=name, hits=hits, mean=np.mean(hits, axis=0).tolist())), flush=True)


if __name__ == "__main__":
    if len(sys.argv) == 3:
        rank(*sys.argv[1:])
    else:
        replay(sys.argv[1])
