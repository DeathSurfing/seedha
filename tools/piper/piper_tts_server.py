#!/usr/bin/env python3
"""Small Piper TTS sidecar for the Docker demo.

The agents POST {"text": "...", "voice": "priya"} to /tts and receive a mono
WAV. Piper is the primary engine; espeak-ng is the fallback if Piper or a voice
is unavailable. No model is downloaded at runtime.
"""

from __future__ import annotations

import json
import os
import subprocess
import tempfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PIPER = os.environ.get("PIPER_EXE", "/opt/piper/piper")
VOICE_DIR = os.environ.get("PIPER_VOICE_DIR", "/voices")
PORT = int(os.environ.get("PIPER_PORT", "11500"))

DEFAULT_VOICE = "kathleen.onnx"
VOICES = {
    "neha": "lessac.onnx",
    "priya": "kathleen.onnx",
    "suresh": "alan.onnx",
    "prober": "alan.onnx",
    "dan": "alan.onnx",
    "tara": "kathleen.onnx",
}


def synthesize(text: str, voice: str, path: str) -> bool:
    model = os.path.join(VOICE_DIR, VOICES.get(voice, DEFAULT_VOICE))
    try:
        completed = subprocess.run(
            [PIPER, "--model", model, "--output_file", path],
            input=text.encode("utf-8"),
            cwd="/opt/piper",
            capture_output=True,
            timeout=120,
        )
        if completed.returncode == 0 and os.path.getsize(path) > 44:
            return True
    except (OSError, subprocess.SubprocessError):
        pass

    try:
        completed = subprocess.run(
            ["espeak-ng", "-w", path, text],
            capture_output=True,
            timeout=60,
        )
        return completed.returncode == 0 and os.path.getsize(path) > 44
    except (OSError, subprocess.SubprocessError):
        return False


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def log_message(self, fmt: str, *args) -> None:
        return

    def _json(self, status: int, body: dict) -> None:
        data = json.dumps(body).encode("utf-8")
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.send_header("connection", "close")
        self.end_headers()
        self.wfile.write(data)
        self.close_connection = True

    def do_GET(self) -> None:
        if self.path == "/health":
            self._json(200, {"status": "ok", "engine": "piper", "voices": len(VOICES)})
            return
        self._json(404, {"error": "not found"})

    def do_POST(self) -> None:
        if self.path != "/tts":
            self._json(404, {"error": "not found"})
            return
        try:
            length = int(self.headers.get("content-length", "0"))
            body = json.loads(self.rfile.read(length) or b"{}")
        except (ValueError, json.JSONDecodeError):
            self._json(400, {"error": "invalid json"})
            return

        text = " ".join(str(body.get("text", "")).split())
        if not text:
            self._json(400, {"error": "text is required"})
            return
        voice = str(body.get("voice", "priya"))

        handle = tempfile.NamedTemporaryFile(suffix=".wav", delete=False)
        path = handle.name
        handle.close()
        try:
            if not synthesize(text, voice, path):
                self._json(503, {"error": "tts failed"})
                return
            with open(path, "rb") as audio:
                data = audio.read()
        finally:
            try:
                os.unlink(path)
            except OSError:
                pass

        self.send_response(200)
        self.send_header("content-type", "audio/wav")
        self.send_header("content-length", str(len(data)))
        self.send_header("connection", "close")
        self.end_headers()
        self.wfile.write(data)
        self.close_connection = True


def main() -> None:
    print(f"piper tts listening on 0.0.0.0:{PORT}", flush=True)
    ThreadingHTTPServer(("0.0.0.0", PORT), Handler).serve_forever()


if __name__ == "__main__":
    main()
