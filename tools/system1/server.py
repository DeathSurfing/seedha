#!/usr/bin/env python3
"""System 1 detector sidecar on 127.0.0.1:11502.

POST /ingest?stream=<id>&start_ms=<ms> with 16 kHz mono int16 PCM returns
per-frame labels and the confirmed music window. POST /reset?stream=<id>
clears a stream. GET /health reports the model and licence.
"""

from __future__ import annotations

import argparse
import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

from classifier import Engine

ENGINE: Engine | None = None
LOCK = threading.Lock()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt: str, *args) -> None:  # keep the line calm
        return

    def _json(self, status: int, body: dict) -> None:
        data = json.dumps(body).encode("utf-8")
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self) -> None:
        path = urlparse(self.path).path
        if path == "/health":
            assert ENGINE is not None
            self._json(200, ENGINE.health())
            return
        self._json(404, {"error": "not found"})

    def do_POST(self) -> None:
        parsed = urlparse(self.path)
        query = parse_qs(parsed.query)
        stream_id = (query.get("stream") or ["default"])[0]
        assert ENGINE is not None

        if parsed.path == "/reset":
            with LOCK:
                ENGINE.reset(stream_id)
            self._json(200, {"ok": True})
            return

        if parsed.path != "/ingest":
            self._json(404, {"error": "not found"})
            return

        try:
            start_ms = int((query.get("start_ms") or ["0"])[0])
        except ValueError:
            self._json(400, {"error": "start_ms must be an integer"})
            return
        length = int(self.headers.get("content-length", "0"))
        if length <= 0 or length % 2 != 0:
            self._json(400, {"error": "body must be 16-bit PCM"})
            return
        body = self.rfile.read(length)
        with LOCK:
            result = ENGINE.ingest(stream_id, start_ms, body)
        self._json(200, result)


def main() -> int:
    global ENGINE
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=11502)
    args = parser.parse_args()

    ENGINE = Engine()
    server = ThreadingHTTPServer((args.host, args.port), Handler)
    print(f"system1 listening on http://{args.host}:{args.port}", flush=True)
    server.serve_forever()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
