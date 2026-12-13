"""Small English QA set. Positive labels are exact candidate strings, never authoritative facts."""
import json
import re
import resource
import statistics
import time

CASES = (
    ("Host alpha.example reported an ordinary heartbeat.", ()),
    ("The backup finished after a routine maintenance check.", ()),
    ("The analyst observed Emotet in an isolated synthetic sample.", ("Emotet",)),
    ("The file contained WannaCry and the report mentioned WannaCry twice.", ("WannaCry",)),
    ("Synthetic review of CVE-2021-44228 on the isolated service.", ("CVE-2021-44228",)),
    ("The affected package references CVE-2023-12345 in its advisory.", ("CVE-2023-12345",)),
    ("A report associated example.org with a synthetic incident.", ("example.org",)),
    ("The file digest was " + "abc123de"*8 + " in the test report.", ("abc123de"*8,)),
    ("The blue team investigated an unexpected account lockout.", ()),
    ("The report described a benign synthetic laboratory event. "*5 + "Emotet was mentioned.", ("Emotet",)),
    ("گزارش آزمایشی درباره یک رویداد عادی", ()),
    ("The isolated service sent a routine heartbeat. "*12, ()),
)
PATTERN = re.compile(r"\b(?:CVE-\d{4}-\d{4,}|[0-9a-f]{64}|example\.org)\b")


def report(rows):
    tp = sum(len(a & b) for a,b in rows)
    fp = sum(len(a - b) for a,b in rows)
    fn = sum(len(b - a) for a,b in rows)
    negatives = sum(not b for _,b in rows)
    return dict(tp=tp, fp=fp, fn=fn, precision=tp/(tp+fp) if tp+fp else None,
                recall=tp/(tp+fn), f1=2*tp/(2*tp+fp+fn),
                negative_fpr=sum(bool(a) and not b for a,b in rows)/negatives)


def main():
    from soorin.services.cpu_models import Engine
    begin = time.monotonic()
    engine = Engine("ner", "/ner")
    engine.load()
    load = time.monotonic()-begin
    model, parser, latency = [], [], []
    duplicate = emitted = exact = 0
    for text, gold in CASES:
        if not text.isascii() or not 16 <= len(text) <= 384:
            continue
        start = time.monotonic()
        result = engine.infer("/ner", {"text":text})
        latency.append(time.monotonic()-start)
        predictions = [r["value"] for r in result["proposals"] if r["score"] >= .8]
        duplicate += len(predictions)-len(set(predictions))
        emitted += len(predictions)
        exact += sum(v in gold and v in text for v in predictions)
        model.append((set(predictions),set(gold)))
        parser.append((set(PATTERN.findall(text)),set(gold)))
    print(json.dumps(dict(model=engine.name, cases=len(CASES), eligible=len(model), load=load,
          observed=report(model), regex_control=report(parser), duplicates=duplicate,
          exact_fraction=exact/emitted if emitted else None, emitted=emitted,
          median=statistics.median(latency), times=latency, cpu=time.process_time(),
          rss_kib=resource.getrusage(resource.RUSAGE_SELF).ru_maxrss)))


if __name__ == "__main__":
    main()
