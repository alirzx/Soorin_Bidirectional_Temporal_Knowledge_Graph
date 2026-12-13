"""Generate deterministic, synthetic V2 QA input. No imports from production data stores."""
import argparse
import hashlib
import json
from pathlib import Path
from random import Random

from soorin.tests.mock_splunk.scripts.curated_qa_dataset import make_record

PROFILE = "agentic-soc.splunk-curated.v1"


def generate(count, distribution="mixed", held_out=False):
    rng = Random(86023 if held_out else 23517)
    offset = 10000 if held_out else 0
    repeat = {"high": .95, "medium": .5, "unique": .03, "mixed": .4}[distribution]
    for i in range(count):
        j = i + offset
        template = offset + rng.randrange(8) if rng.random() < repeat else j
        rich = i % 23 == 3
        if rich:
            record = make_record(j)
        else:
            record = dict(alert_row_id=f"synthetic-v2-{j}", title=f"Synthetic login anomaly {template}",
                          event_time="2026-11-01T10:00:00Z", source_revision_id="rev-a",
                          source_updated_at="2026-11-01T10:01:00Z",
                          src_ip=f"192.0.2.{1+template%200}", dest_ip=f"198.51.100.{1+template%200}",
                          network_scope=f"lab-{template%3}")
            if template % 7 == 1:
                record["src_ip"] = f"2001:db8::{template+1:x}"
            if i % 9:
                record.update(host=f"node-{template%121}.example",
                              user=f"{'svc' if i%5==1 else 'user'}-{template%17}")
            if i % 11 == 2:
                del record["dest_ip"]
            if i % 19 == 7:
                record["title"] += " synthetic" * 60
        preview = i % 50 == 0
        if preview:
            record["description"] = "The analyst observed Emotet in an isolated synthetic sample."
        yield {"scope": i % 2, "preview": preview, "replay": i % 101 == 0,
               "revision": i % 211 == 2 and not rich,
               "expect": {"alert": record["alert_row_id"], "source": record.get("src_ip"),
                          "destination": record.get("dest_ip"), "host": record.get("host", record.get("hostname")),
                          "evidence": "splunk:" + record["alert_row_id"]},
               "body": {"profile": PROFILE, "record": record}}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--count", type=int, default=5000)
    parser.add_argument("--distribution", choices=("high", "medium", "unique", "mixed"), default="mixed")
    parser.add_argument("--held-out", action="store_true")
    args = parser.parse_args()
    if not 1 <= args.count <= 5000:
        parser.error("count outside 1..5000")
    digest = hashlib.sha256()
    with args.output.open("xb") as file:
        for item in generate(args.count, args.distribution, args.held_out):
            line = (json.dumps(item, sort_keys=True) + "\n").encode()
            file.write(line)
            digest.update(line)
    print(args.count, args.distribution, digest.hexdigest())


if __name__ == "__main__":
    main()
