#!/usr/bin/env python3
"""TADA-1B TTS sidecar for the GPU demo.

POST {"text": "...", "voice": "priya"} to /tts returns a mono WAV. TADA clones
the four Indic Parler reference voices in assets/audio/tada/refs, then runs one
autoregressive step per text token instead of a fixed audio frame rate. That is
the speed win over a frame-based TTS. IDs and years are not normalised, so the
spelled complaint ID and visit year stay intelligible.
"""

from __future__ import annotations

import hashlib
import json
import os
import threading
import time
import traceback
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import numpy as np
import soundfile as sf
import torch
import torchaudio
import transformers
from tada.modules.encoder import Encoder, EncoderOutput
from tada.modules.tada import TadaForCausalLM

MODEL_DIR = Path(os.environ.get("TADA_MODEL_DIR", "/models/tada-1b"))
REFS_DIR = Path(os.environ.get("TADA_REFS_DIR", "/refs"))
CACHE_DIR = Path(os.environ.get("TADA_CACHE_DIR", "/cache"))
PROMPTS_DIR = CACHE_DIR / "tada-prompts"
CODEC_REPO = os.environ.get("TADA_CODEC_REPO", "HumeAI/tada-codec")
TOKENIZER = os.environ.get("TADA_TOKENIZER", "/models/llama-tokenizer")
PORT = int(os.environ.get("TADA_PORT", "11500"))
DEVICE = "cuda" if torch.cuda.is_available() else "cpu"
CACHE_VERSION = f"tada-v2|{MODEL_DIR.name}"

VOICE_ALIASES = {
    "neha": "neha",
    "priya": "priya",
    "suresh": "suresh",
    "prober": "prober",
    "dan": "prober",
    "tara": "priya",
}

_ORIGINAL_TOKENIZER = transformers.AutoTokenizer.from_pretrained


def _patched_tokenizer(name, *args, **kwargs):
    if str(name) in ("meta-llama/Llama-3.2-1B", "meta-llama/Llama-3.2-3B"):
        name = TOKENIZER
    return _ORIGINAL_TOKENIZER(name, *args, **kwargs)


transformers.AutoTokenizer.from_pretrained = _patched_tokenizer

MODEL = None
PROMPTS: dict[str, EncoderOutput] = {}
SAMPLE_RATE = 24_000
LOCK = threading.Lock()


def log(message: str) -> None:
    print(f"tada tts: {message}", flush=True)


def load_refs() -> dict:
    return json.loads((REFS_DIR / "refs.json").read_text(encoding="utf-8"))


def build_prompts(refs: dict) -> None:
    PROMPTS_DIR.mkdir(parents=True, exist_ok=True)
    missing = [
        voice for voice in refs if not (PROMPTS_DIR / f"{voice}.pt").exists()
    ]
    if missing:
        log(f"encoding {len(missing)} reference voices")
        encoder = Encoder.from_pretrained(CODEC_REPO, subfolder="encoder").to(DEVICE)
        for voice in missing:
            ref = refs[voice]
            audio, sample_rate = torchaudio.load(str(REFS_DIR / ref["file"]))
            started = time.perf_counter()
            prompt = encoder(
                audio.to(DEVICE),
                text=[ref["text"]],
                sample_rate=sample_rate,
            )
            if DEVICE == "cuda":
                torch.cuda.synchronize()
            prompt.save(str(PROMPTS_DIR / f"{voice}.pt"))
            log(f"encoded {voice} in {time.perf_counter() - started:.1f}s")
            del prompt
        del encoder
        if DEVICE == "cuda":
            torch.cuda.empty_cache()
    for voice in refs:
        PROMPTS[voice] = EncoderOutput.load(
            str(PROMPTS_DIR / f"{voice}.pt"), device=DEVICE
        )


def load() -> None:
    global MODEL, SAMPLE_RATE
    log(f"loading on {DEVICE}")
    started = time.perf_counter()
    MODEL = TadaForCausalLM.from_pretrained(
        str(MODEL_DIR), torch_dtype=torch.bfloat16
    ).to(DEVICE)
    MODEL.eval()
    SAMPLE_RATE = int(
        getattr(MODEL.decoder.config, "sampling_rate", None) or 24_000
    )
    log(f"loaded in {time.perf_counter() - started:.1f}s at {SAMPLE_RATE} Hz")


def warmup() -> None:
    started = time.perf_counter()
    with torch.no_grad():
        MODEL.generate(
            prompt=PROMPTS["priya"],
            text="This is a short warmup for the voice.",
            normalize_text=False,
        )
    if DEVICE == "cuda":
        torch.cuda.synchronize()
    log(f"warmup in {time.perf_counter() - started:.1f}s")


def trim(audio: np.ndarray) -> np.ndarray:
    audio = audio.astype(np.float32)
    peak = float(np.max(np.abs(audio))) if audio.size else 0.0
    if peak <= 1e-5:
        return audio
    threshold = peak * 0.01
    above = np.flatnonzero(np.abs(audio) > threshold)
    if above.size:
        start = max(0, int(above[0]) - int(0.05 * SAMPLE_RATE))
        end = min(len(audio), int(above[-1]) + int(0.08 * SAMPLE_RATE))
        audio = audio[start:end]
    audio = audio / peak * 0.92
    fade = min(int(0.01 * SAMPLE_RATE), len(audio) // 2)
    if fade:
        audio[:fade] *= np.linspace(0.0, 1.0, fade, dtype=np.float32)
        audio[-fade:] *= np.linspace(1.0, 0.0, fade, dtype=np.float32)
    return audio


def synthesize(text: str, voice: str) -> bytes:
    key = VOICE_ALIASES.get(voice, "priya")
    prompt = PROMPTS[key]
    cache_key = hashlib.sha256(
        f"{CACHE_VERSION}|{key}|{text}".encode("utf-8")
    ).hexdigest()
    cached = CACHE_DIR / f"{cache_key}.wav"
    if cached.exists():
        return cached.read_bytes()

    started = time.perf_counter()
    with torch.no_grad():
        output = MODEL.generate(prompt=prompt, text=text, normalize_text=False)
    if DEVICE == "cuda":
        torch.cuda.synchronize()
    audio = output.audio[0]
    audio = torch.as_tensor(audio).detach().float().cpu().numpy()
    audio = trim(audio.reshape(-1))
    elapsed = time.perf_counter() - started
    log(
        f"{key} {len(text)} chars -> {len(audio) / SAMPLE_RATE:.2f}s audio "
        f"in {elapsed:.2f}s"
    )

    buffer = f"{cache_key}.part"
    sf.write(
        CACHE_DIR / buffer,
        audio,
        SAMPLE_RATE,
        subtype="PCM_16",
        format="WAV",
    )
    os.replace(CACHE_DIR / buffer, cached)
    return cached.read_bytes()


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
            self._json(
                200,
                {
                    "status": "ok",
                    "engine": "tada-1b",
                    "device": DEVICE,
                    "voices": sorted(PROMPTS),
                    "model": str(MODEL_DIR),
                },
            )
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

        try:
            with LOCK:
                data = synthesize(text, voice)
        except Exception as error:
            traceback.print_exc()
            self._json(503, {"error": str(error)})
            return

        self.send_response(200)
        self.send_header("content-type", "audio/wav")
        self.send_header("content-length", str(len(data)))
        self.send_header("connection", "close")
        self.end_headers()
        self.wfile.write(data)
        self.close_connection = True


def main() -> None:
    CACHE_DIR.mkdir(parents=True, exist_ok=True)
    log(f"device={DEVICE} model={MODEL_DIR} tokenizer={TOKENIZER}")
    refs = load_refs()
    build_prompts(refs)
    load()
    warmup()
    log(f"listening on 0.0.0.0:{PORT}")
    ThreadingHTTPServer(("0.0.0.0", PORT), Handler).serve_forever()


if __name__ == "__main__":
    main()
