"""Small held-out component experiments. No application authorization or history claims."""
import argparse
import http.client
import json
import math
import statistics
import time

from soorin.services.cpu_models import MODELS

# Relevance is attached before inference. All strings are synthetic.
PAIRS = (
    ("alert synth-804", "Alert synth-804 reports an authentication anomaly"),
    ("originated from 192.0.2.31", "Source IP 192.0.2.31 destination IP 198.51.100.40"),
    ("destination 192.0.2.31", "Source IP 198.51.100.40 destination IP 192.0.2.31"),
    ("rare indicator rare.example", "Indicator rare.example reported during scheduled review"),
    ("Repeated authentication failures for the backup service", "Multiple failed logins involving the backup service account"),
    ("Case synthetic-c45", "Member alert for case synthetic-c45 reported by a service identity"),
    ("alpha.example before 2026-03-10", "2026-03-01 observation for host alpha.example"),
    ("alpha.example since 2026-03-10", "2026-03-12 observation for host alpha.example"),
    ("address ownership conflict", "Conflicting simultaneous observations for the same address"),
    ("MITRE T1078", "Detection rule version 3 reported MITRE T1078"),
    ("rule identity r44 version 2", "Detection rule r44 version 2 login anomaly"),
    ("IPv6 2001:db8::4", "Observed source address 2001:db8::4 during service review"),
)


def post(role, values, query=None):
    if role not in ("embedding", "reranker"):
        raise ValueError("unapproved role")
    embed = role == "embedding"
    port = 58460 if embed else 58461
    request = {"input": values} if embed else {"query": query, "texts": values}
    request["model"] = "@".join(MODELS[role])
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    try:
        begin = time.monotonic()
        connection.request("POST", "/v1/embeddings" if embed else "/rerank",
                           json.dumps(request).encode(), {"Content-Type": "application/json"})
        response = connection.getresponse()
        if response.status != 200:
            raise RuntimeError(f"HTTP {response.status}")
        body = json.loads(response.read(2_000_000))
        rows = body["data"] if embed else body
        if sorted(r["index"] for r in rows) != list(range(len(values))):
            raise RuntimeError("model returned incomplete ranking")
        rows.sort(key=lambda r:r["index"])
        return [r["embedding" if embed else "score"] for r in rows], time.monotonic()-begin
    finally:
        connection.close()


def metrics(rankings, k=4):
    return dict(recall=statistics.mean(int(r <= k) for r in rankings),
                precision=statistics.mean(int(r <= k)/k for r in rankings),
                mrr=statistics.mean(1/r if r <= k else 0 for r in rankings),
                ndcg=statistics.mean(1/math.log2(1+r) if r <= k else 0 for r in rankings))


def run():
    texts = [d for _, d in PAIRS] + [
        f"Alert synth-{500+i} routine activity on alpha.example involving service account {i}."
        for i in range(36)]
    for size in (1, 2, 4, 8, 16):
        times = []
        for i in range(0, 16, size):
            _,elapsed = post("embedding",texts[i:i+size])
            times.append(elapsed)
        print(json.dumps(dict(role="embedding", size=size, http_s=times, wall=sum(times))), flush=True)
    for size in (4, 8, 16):
        for window in (4, 8, 12, 16, 24, 48):
            times = []
            for i in range(0,window,size):
                _,elapsed = post("reranker",texts[i:min(window,i+size)],PAIRS[1][0])
                times.append(elapsed)
            print(json.dumps(dict(role="reranker",size=size,window=window,http_s=times,
                                  total=sum(times),exceeds_deadline=sum(times)>30)),flush=True)
    dense, _ = post("embedding", texts[:12])
    queries, _ = post("embedding", [q for q,_ in PAIRS])
    for mode in ("cosine","cross_encoder"):
        ranks, times = [], []
        for i,(query,_) in enumerate(PAIRS):
            if mode == "cosine":
                scores = [sum(a*b for a,b in zip(queries[i],v)) for v in dense]
            else:
                scores,elapsed = post("reranker",texts[:12],query)
                times.append(elapsed)
            ranks.append(sorted(range(len(scores)),key=lambda j:-scores[j]).index(i)+1)
        print(json.dumps(dict(mode=mode,k=4,ranks=ranks,http_s=times,**metrics(ranks))),flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--local-pinned", action="store_true", required=True)
    parser.parse_args()
    run()
