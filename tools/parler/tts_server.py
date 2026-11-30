#!/usr/bin/env python3
"""Indic Parler TTS sidecar for the GPU demo.

POST {"text": "...", "voice": "priya"} to /tts returns a mono WAV. The model
runs on CUDA when available and is compiled for the demo. Generated lines are
trimmed, normalised, and cached by voice and text, so replays are instant.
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
from huggingface_hub import snapshot_download
from parler_tts import ParlerTTSForConditionalGeneration
from transformers import AutoTokenizer

MODEL_DIR = Path(os.environ.get("PARLER_MODEL_DIR", "/models/indic-parler-tts"))
CACHE_DIR = Path(os.environ.get("PARLER_CACHE_DIR", "/cache"))
REPO = os.environ.get("PARLER_REPO", "RXD03/indic-parler-tts")
EXPECTED_SHA = os.environ.get(
    "PARLER_SHA256",
    "c68daecb60f80c8f1faf0a6d2e6ddd6de8e224fb19750f3e9a33bca43c552c90",
)
PORT = int(os.environ.get("PARLER_PORT", "11500"))
DEVICE = "cuda" if torch.cuda.is_available() else "cpu"
COMPILE = os.environ.get("PARLER_COMPILE", "1") == "1" and DEVICE == "cuda"
MAX_TOKENS = 96
CACHE_VERSION = "v1"

# The speaker names are the English voices from the Indic Parler-TTS card.
# "very clear audio" is the phrase the card recommends for the cleanest output.
VOICE_DESCRIPTIONS = {
    "neha": (
        "Sneha speaks with a warm, clear Indian English accent at a moderate "
        "pace. The recording is very clear audio, with a close-sounding voice "
        "and no background noise."
    ),
    "priya": (
        "Priya speaks with a calm, clear Indian English accent at a moderate "
        "pace. The recording is very clear audio, with a close-sounding voice "
        "and no background noise."
    ),
    "suresh": (
        "Raghav speaks with a warm, clear Indian English accent at a moderate "
        "pace. The recording is very clear audio, with a close-sounding voice "
        "and no background noise."
    ),
    "prober": (
        "Vikas speaks with a clear Indian English accent at a moderate pace. "
        "The recording is very clear audio, with a close-sounding voice and no "
        "background noise."
    ),
}
VOICE_ALIASES = {
    "neha": "neha",
    "priya": "priya",
    "suresh": "suresh",
    "prober": "prober",
    "dan": "prober",
    "tara": "priya",
}

MODEL = None
TOKENIZER = None
DESCRIPTION_TOKENIZER = None
SAMPLE_RATE = 44_100
FRAME_RATE = 86
COMPILED = False
ORIGINAL_FORWARD = None
LOCK = threading.Lock()


def log(message: str) -> None:
    print(f"parler tts: {message}", flush=True)


def ensure_model() -> None:
    MODEL_DIR.mkdir(parents=True, exist_ok=True)
    if not (MODEL_DIR / "config.json").exists():
        log(f"downloading {REPO} into {MODEL_DIR}")
        snapshot_download(repo_id=REPO, local_dir=str(MODEL_DIR))
    verify_weights()


def verify_weights() -> None:
    weights = MODEL_DIR / "model.safetensors"
    marker = MODEL_DIR / ".verified"
    if not weights.exists():
        raise RuntimeError(f"missing {weights}")
    if marker.exists():
        return
    log("verifying the model weights")
    digest = hashlib.sha256()
    with weights.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    actual = digest.hexdigest()
    if EXPECTED_SHA and actual != EXPECTED_SHA:
        raise RuntimeError(
            f"model weights do not match the pinned Indic Parler mirror: {actual}"
        )
    marker.write_text(actual, encoding="utf-8")
    log("model weights verified")


def load() -> None:
    global MODEL, TOKENIZER, DESCRIPTION_TOKENIZER, SAMPLE_RATE, FRAME_RATE, COMPILED
    global ORIGINAL_FORWARD

    log(f"loading on {DEVICE}")
    started = time.perf_counter()
    MODEL = ParlerTTSForConditionalGeneration.from_pretrained(
        str(MODEL_DIR),
        torch_dtype=torch.float32,
        attn_implementation="eager",
    ).to(DEVICE)
    MODEL.eval()
    TOKENIZER = AutoTokenizer.from_pretrained(str(MODEL_DIR))
    DESCRIPTION_TOKENIZER = AutoTokenizer.from_pretrained(
        MODEL.config.text_encoder._name_or_path
    )
    if TOKENIZER.pad_token is None:
        TOKENIZER.pad_token = TOKENIZER.eos_token
    SAMPLE_RATE = int(MODEL.config.audio_encoder.sampling_rate)
    FRAME_RATE = int(MODEL.config.audio_encoder.frame_rate)
    log(f"loaded in {time.perf_counter() - started:.1f}s at {SAMPLE_RATE} Hz")

    if DEVICE == "cuda":
        torch.backends.cuda.matmul.allow_tf32 = True
        torch.backends.cudnn.allow_tf32 = True
    if COMPILE:
        try:
            from transformers.cache_utils import StaticCache

            if not hasattr(StaticCache, "max_batch_size"):
                StaticCache.max_batch_size = property(lambda self: self.batch_size)
            ORIGINAL_FORWARD = MODEL.forward
            MODEL.generation_config.cache_implementation = "static"
            MODEL.forward = torch.compile(MODEL.forward, mode="default", dynamic=True)
            COMPILED = True
            log("forward pass compiled")
        except Exception:
            COMPILED = False
            MODEL.forward = ORIGINAL_FORWARD
            log("compile failed, continuing eagerly")
            traceback.print_exc()


def encode(description: str, text: str) -> dict:
    description_ids = DESCRIPTION_TOKENIZER(
        description,
        return_tensors="pt",
        padding="max_length",
        max_length=MAX_TOKENS,
        truncation=True,
    ).to(DEVICE)
    prompt_ids = TOKENIZER(
        text,
        return_tensors="pt",
        padding="max_length",
        max_length=MAX_TOKENS,
        truncation=True,
    ).to(DEVICE)
    return {
        "input_ids": description_ids.input_ids,
        "attention_mask": description_ids.attention_mask,
        "prompt_input_ids": prompt_ids.input_ids,
        "prompt_attention_mask": prompt_ids.attention_mask,
    }


def warmup() -> None:
    text = "This is a short warmup for the voice."
    inputs = encode(VOICE_DESCRIPTIONS["priya"], text)
    rounds = 2 if COMPILED else 1
    started = time.perf_counter()
    for _ in range(rounds):
        with torch.no_grad():
            MODEL.generate(**inputs, do_sample=True, min_new_tokens=8)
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
    description = VOICE_DESCRIPTIONS[key]
    cache_key = hashlib.sha256(
        f"{CACHE_VERSION}|{key}|{text}".encode("utf-8")
    ).hexdigest()
    cached = CACHE_DIR / f"{cache_key}.wav"
    if cached.exists():
        return cached.read_bytes()

    limit = min(2610, max(256, len(text.split()) * 45))
    inputs = encode(description, text)
    seed = int(cache_key[:8], 16) % (2**31 - 1)
    torch.manual_seed(seed)
    if DEVICE == "cuda":
        torch.cuda.manual_seed_all(seed)
    started = time.perf_counter()
    with torch.no_grad():
        generation = MODEL.generate(
            **inputs,
            do_sample=True,
            temperature=0.8,
            min_new_tokens=10,
            max_new_tokens=limit,
        )
    if DEVICE == "cuda":
        torch.cuda.synchronize()
    audio = generation[0].to(torch.float32).cpu().numpy()
    audio = trim(audio)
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
                    "engine": "indic-parler-tts",
                    "device": DEVICE,
                    "compiled": COMPILED,
                    "model": REPO,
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
    global COMPILED
    CACHE_DIR.mkdir(parents=True, exist_ok=True)
    log(f"device={DEVICE} compile={COMPILE} model={REPO}")
    ensure_model()
    load()
    try:
        warmup()
    except Exception:
        traceback.print_exc()
        log("compiled warmup failed, falling back to eager")
        COMPILED = False
        if ORIGINAL_FORWARD is not None:
            MODEL.forward = ORIGINAL_FORWARD
        MODEL.generation_config.cache_implementation = None
        warmup()
    log(f"listening on 0.0.0.0:{PORT}")
    ThreadingHTTPServer(("0.0.0.0", PORT), Handler).serve_forever()


if __name__ == "__main__":
    main()
