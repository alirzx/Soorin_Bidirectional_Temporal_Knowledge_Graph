"""Download-once CPU models and bounded OpenAI/TEI-compatible inference.

Run `python -m soorin.services.cpu_models download --role embedding` explicitly.
Normal `serve` startup is offline and fails if that exact snapshot is missing.
"""
from __future__ import annotations

import argparse
from dataclasses import asdict
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import logging
import math
import os
from pathlib import Path
import threading
import time
from typing import Any
from uuid import UUID, uuid4

MODELS = {
    "embedding": ("BAAI/bge-m3", "5617a9f61b028005a4858fdac845db406aefb181"),
    "reranker": ("BAAI/bge-reranker-v2-m3", "953dc6f6f85a1b2dbfca4c34a2796e7dde08d41e"),
    "ner": ("bnsapa/cybersecurity-ner", "1ad52f1a7686a58da2a427c0706d8b868df47181"),
}
MAX_BATCH = 16
MAX_CHARS = 16000
MAX_BYTES = 300000
LOGGER = logging.getLogger("soorin.inference")


def texts(value: Any) -> list[str]:
    rows = [value] if isinstance(value, str) else value
    if not isinstance(rows, list) or not 1 <= len(rows) <= MAX_BATCH:
        raise ValueError("batch must contain 1..16 strings")
    if any(not isinstance(row, str) or not row.strip() or len(row) > MAX_CHARS for row in rows):
        raise ValueError("texts must be nonempty and at most 16000 characters")
    return rows


def model_event(engine, event, *, level=logging.DEBUG, **fields):
    if LOGGER.isEnabledFor(level):
        LOGGER.log(level, json.dumps({"event": event, "role": engine.role,
                                      "model": engine.name, **fields}))


class Engine:
    def __init__(self, role: str, cache: str, *, model: Any = None):
        self.role = role
        self.model_id, self.revision = MODELS[role]
        self.name = f"{self.model_id}@{self.revision}"
        self.cache = cache
        self.model = model
        self.duplicate_inputs_avoided = 0
        self.calls = 0
        self.failed_calls = 0
        self.input_items = 0
        self.model_input_items = 0
        self.total_seconds = 0.0
        self.stats_lock = threading.Lock()
        self.lock = threading.Lock()

    def load(self) -> None:
        if self.model is not None:
            return
        from huggingface_hub import snapshot_download
        import torch
        threads = int(os.environ.get("SOORIN_MODEL_THREADS", "2"))
        if not 1 <= threads <= 8:
            raise ValueError("invalid CPU model thread count")
        torch.set_num_threads(threads)
        path = snapshot_download(self.model_id, revision=self.revision, cache_dir=self.cache, local_files_only=True)
        if self.role == "embedding":
            from sentence_transformers import SentenceTransformer
            self.model = SentenceTransformer(path, device="cpu", local_files_only=True, trust_remote_code=False)
            self.model.max_seq_length = 512
        elif self.role == "reranker":
            from sentence_transformers import CrossEncoder
            self.model = CrossEncoder(path, device="cpu", local_files_only=True, trust_remote_code=False, max_length=512)
        else:
            from soorin.extraction.cpu_cyber_ner import CpuCyberNer
            self.model = CpuCyberNer(model=path, local_files_only=True)
            self.model._load()

    def validate_request(self, path: str, body: dict[str, Any]) -> None:
        requested = body.get("model", self.name)
        if not isinstance(requested, str) or requested not in {self.name, self.model_id}:
            raise ValueError("requested model does not match this service")
        if path == "/v1/embeddings" and self.role == "embedding":
            texts(body.get("input"))
        elif path == "/rerank" and self.role == "reranker":
            if not isinstance(body.get("query"), str):
                raise ValueError("query must be one string")
            texts(body['query'])
            texts(body.get('texts'))
        elif path == "/ner" and self.role == "ner":
            if not isinstance(body.get("text"), str):
                raise ValueError("text must be one string")
            texts(body['text'])
        else:
            raise ValueError("endpoint does not match service role")

    def snapshot(self) -> dict[str, Any]:
        # Health checks must not wait behind model execution.
        with self.stats_lock:
            return {"calls": self.calls, "failed_calls": self.failed_calls,
                    "input_items": self.input_items,
                    "model_input_items": self.model_input_items,
                    "duplicate_inputs_avoided": self.duplicate_inputs_avoided,
                    "inference_seconds": self.total_seconds}

    def infer(self, path: str, body: dict[str, Any]) -> Any:
        self.validate_request(path, body)
        with self.lock:
            self.load()
            started = time.perf_counter()
            batch = body.get("texts", body.get("input"))
            input_items = len(batch) if isinstance(batch, list) else 1
            model_items = 0
            failed = True
            try:
                if path == "/v1/embeddings" and self.role == "embedding":
                    rows = texts(body.get("input"))
                    unique = list(dict.fromkeys(rows))
                    model_items = len(unique)
                    vectors = self.model.encode(unique, batch_size=4, normalize_embeddings=True, show_progress_bar=False).tolist()
                    if len(vectors) != len(unique) or any(len(v) != 1024 or any(not math.isfinite(x) for x in v) or not any(v) for v in vectors):
                        raise ValueError("model returned invalid embedding dimensions")
                    by_text = dict(zip(unique, vectors))
                    failed = False
                    return {"object": "list", "model": self.name, "data": [
                        {"object": "embedding", "index": i, "embedding": by_text[row]} for i, row in enumerate(rows)
                    ]}
                if path == "/rerank" and self.role == "reranker":
                    query = texts(body.get("query"))[0]
                    rows = texts(body.get("texts"))
                    unique = list(dict.fromkeys(rows))
                    model_items = len(unique)
                    scores = self.model.predict([(query, row) for row in unique], batch_size=4, show_progress_bar=False).tolist()
                    if len(scores) != len(unique) or any(not math.isfinite(float(score)) for score in scores):
                        raise ValueError("model returned invalid scores")
                    by_text = dict(zip(unique, scores))
                    failed = False
                    return sorted([{"index": i, "score": float(by_text[row])} for i, row in enumerate(rows)], key=lambda row: (-row["score"], row["index"]))
                if path == "/ner" and self.role == "ner":
                    text = texts(body.get("text"))[0]
                    model_items = 1
                    proposals = [dict(asdict(row), model_version=self.name) for row in self.model.extract(text)]
                    failed = False
                    return {"model": self.name, "review_required": True, "proposals": proposals}
                raise ValueError("endpoint does not match service role")
            finally:
                elapsed = time.perf_counter() - started
                with self.stats_lock:
                    self.calls += 1
                    self.failed_calls += int(failed)
                    self.input_items += input_items
                    self.model_input_items += model_items
                    self.duplicate_inputs_avoided += input_items - model_items
                    self.total_seconds += elapsed


def initialize(role: str, cache: str) -> str:
    # Compatibility alias: artifact preparation must never load weights.
    from .artifacts import download
    return download(role, cache)["cache"]


class InferenceGate:
    """One inference plus at most four waiters across all model roles."""
    def __init__(self, capacity: int = 5, wait_seconds: float = 6):
        self.queue_capacity = capacity - 1
        self.slots = threading.BoundedSemaphore(capacity)
        self.active = threading.BoundedSemaphore(1)
        self.wait_seconds = wait_seconds
        self.lock = threading.Lock()
        self.running = self.waiting = self.rejected = 0

    @classmethod
    def configured(cls) -> InferenceGate:
        waiters = int(os.getenv("SOORIN_MODEL_QUEUE_CAPACITY", "4"))
        wait = float(os.getenv("SOORIN_MODEL_QUEUE_TIMEOUT_SECONDS", "6"))
        if not 0 <= waiters <= 4 or not 0 < wait <= 120:
            raise ValueError("invalid CPU model queue capacity or timeout")
        return cls(capacity=1 + waiters, wait_seconds=wait)

    def snapshot(self):
        with self.lock:
            return {"active_requests": self.running, "waiting_requests": self.waiting,
                    "queue_rejections": self.rejected}

    def acquire(self) -> bool:
        return self.admit() is None

    def admit(self) -> str | None:
        if not self.slots.acquire(blocking=False):
            with self.lock:
                self.rejected += 1
            return "queue_full"
        with self.lock:
            self.waiting += 1
        acquired = False
        try:
            acquired = self.active.acquire(timeout=self.wait_seconds)
            return None if acquired else "queue_timeout"
        finally:
            with self.lock:
                self.waiting -= 1
                if acquired:
                    self.running += 1
                else:
                    self.rejected += 1
                    self.slots.release()

    def release(self) -> None:
        with self.lock:
            self.running -= 1
            self.active.release()
            self.slots.release()


class BoundedHTTPServer(ThreadingHTTPServer):
    """Bound request parsing as well as inference; no unbounded handler threads."""
    daemon_threads = True

    def __init__(self, *args, **kwargs):
        self.handlers = threading.BoundedSemaphore(8)
        super().__init__(*args, **kwargs)

    def get_request(self):
        request, address = super().get_request()
        request.settimeout(15)
        return request, address

    def process_request(self, request, client_address):
        if not self.handlers.acquire(blocking=False):
            try:
                request.sendall(b'HTTP/1.1 429 Too Many Requests\r\nRetry-After: 2\r\nContent-Length: 0\r\nX-Soorin-Rejection: handler_capacity\r\nConnection: close\r\n\r\n')
            finally:
                self.shutdown_request(request)
            return
        try:
            super().process_request(request, client_address)
        except BaseException:
            self.handlers.release()
            raise

    def process_request_thread(self, request, client_address):
        try:
            super().process_request_thread(request, client_address)
        finally:
            self.handlers.release()


def serve(engine: Engine, host: str, port: int,
          shared_gate: InferenceGate | None = None) -> None:
    engine.load()  # Missing weights fail at startup, never on a first real request.
    gate = shared_gate or InferenceGate.configured()
    token = os.environ.get("SOORIN_MODEL_API_KEY", "")

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_args: Any) -> None:
            pass  # Do not log URLs, payloads, tokens or model exception bodies.

        def respond(self, status: int, value: Any, *, rejection=None) -> None:
            raw = json.dumps(value, allow_nan=False).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(raw)))
            if status == 429:
                self.send_header("Retry-After", "2")
            if rejection:
                self.send_header("X-Soorin-Rejection", rejection)
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self) -> None:
            if self.path == "/v1/models":
                self.respond(200, {"object": "list", "data": [{"id": engine.name, "object": "model", "owned_by": "soorin-local"}]})
            elif self.path in {"/health", "/ready"}:
                self.respond(200, {"ready": True, "role": engine.role, "model": engine.name,
                    "device": "cpu", "dimension": 1024 if engine.role == "embedding" else None,
                    "max_batch": MAX_BATCH, "max_chars": MAX_CHARS, "max_bytes": MAX_BYTES,
                    "max_tokens": 512, "inference_concurrency": 1, "queue_capacity": gate.queue_capacity,
                    "queue_timeout_seconds": gate.wait_seconds, **engine.snapshot(), **gate.snapshot()})
            else:
                self.respond(404, {"error": "not_found"})

        def do_POST(self) -> None:
            import hmac
            if token and not hmac.compare_digest(self.headers.get("Authorization", ""), "Bearer " + token):
                self.respond(401, {"error": "unauthorized"})
                return
            try:
                size = int(self.headers.get("Content-Length", "0"))
                if not 0 < size <= MAX_BYTES:
                    raise ValueError("invalid request size")
                self.connection.settimeout(15)
                body = json.loads(self.rfile.read(size))
                if not isinstance(body, dict):
                    raise ValueError("body must be an object")
                engine.validate_request(self.path, body)
            except (ValueError, KeyError, OSError):
                self.respond(422, {"error": "invalid_model_request"})
                return
            try:
                request_id = str(UUID(self.headers.get("X-Request-Id", "")))
            except ValueError:
                request_id = str(uuid4())
            batch = body.get("texts", body.get("input"))
            fields = {"request_id": request_id, "batch_size": len(batch) if isinstance(batch, list) else 1}
            model_event(engine, "inference.request_received", **fields)
            started = time.perf_counter()
            rejection = gate.admit()
            queue_ms = round((time.perf_counter() - started) * 1000, 2)
            if rejection:
                model_event(engine, "inference.queue_rejected", reason=rejection,
                            queue_wait_ms=queue_ms, **fields, **gate.snapshot())
                self.respond(429, {"error": "busy"}, rejection=rejection)
                return
            model_event(engine, "inference.queue_admitted", queue_wait_ms=queue_ms, **fields, **gate.snapshot())
            began = time.perf_counter()
            model_event(engine, "inference.started", **fields, **gate.snapshot())
            status = 200
            try:
                result = engine.infer(self.path, body)
            except Exception:
                status, result = 503, {"error": "inference_failed"}
            finally:
                gate.release()
            event = "inference.completed" if status == 200 else "inference.failed"
            model_event(engine, event, status=status, queue_wait_ms=queue_ms,
                        duration_ms=round((time.perf_counter() - began) * 1000, 2), **fields, **gate.snapshot())
            # Release inference before writing to a slow client.
            try:
                self.respond(status, result)
            except OSError:
                pass

    server = BoundedHTTPServer((host, port), Handler)
    model_event(engine, "model.ready", level=logging.INFO, port=port)
    server.serve_forever()


def serve_all(cache_root: str, host: str) -> None:
    """Serve all three pinned CPU models in one process on isolated role ports.

    Load from three read-only caches before binding any port. Any missing or
    incompatible snapshot prevents partial service readiness.
    """
    from concurrent.futures import ThreadPoolExecutor

    ports = {"embedding": 8080, "reranker": 8081, "ner": 8082}
    engines: dict[str, Engine] = {}
    for role in ports:
        engines[role] = load_role(role, str(Path(cache_root) / role))
    # A common semaphore prevents simultaneous heavy inference on a CPU host.
    gate = InferenceGate.configured()
    with ThreadPoolExecutor(max_workers=3, thread_name_prefix="soorin-model") as pool:
        futures = [
            pool.submit(serve, engines[role], host, port, gate)
            for role, port in ports.items()
        ]
        for future in futures:
            future.result()


def load_role(role: str, cache: str) -> Engine:
    from .artifacts import verify

    engine = Engine(role, cache)
    model_event(engine, "model.initialization_started", level=logging.INFO)
    if verify(role, cache, hashes=True)["status"] != "PASS":
        raise RuntimeError(f"{role}: artifact verification failed")
    try:
        engine.load()
    except Exception:
        raise RuntimeError(f"{role}: model initialization failed") from None
    return engine


def main() -> None:
    logging.basicConfig(level=logging.DEBUG if os.getenv("SOORIN_MODEL_LOG_LEVEL") == "DEBUG" else logging.INFO,
                        format="%(message)s")
    # Restrict debug output to our metadata, even when dependency loggers exist.
    logging.getLogger().setLevel(logging.WARNING)
    LOGGER.setLevel(logging.DEBUG if os.getenv("SOORIN_MODEL_LOG_LEVEL") == "DEBUG" else logging.INFO)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["init", "download", "verify-artifacts", "serve", "serve-all"])
    parser.add_argument("--role", choices=list(MODELS), required=False)
    parser.add_argument("--cache", default=os.environ.get("HF_HOME", "/models"))
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8080)
    parser.add_argument("--hashes", action="store_true", help="Verify available SHA256 checksums without loading weights")
    args = parser.parse_args()
    if args.command != "serve-all" and not args.role:
        parser.error("--role is required except for serve-all")
    if args.command in {"init", "download", "verify-artifacts"}:
        from .artifacts import download, verify
        result = (verify(args.role, args.cache, hashes=args.hashes)
                  if args.command == "verify-artifacts" else download(args.role, args.cache))
        print(json.dumps(result, indent=2))
        if result["status"] != "PASS":
            raise SystemExit(2)
    elif args.command == "serve-all":
        serve_all(args.cache, args.host)
    else:
        serve(load_role(args.role, args.cache), args.host, args.port)


if __name__ == "__main__":
    main()
