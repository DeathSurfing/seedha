"""Local Chatterbox 0.5B text-to-speech sidecar for the recorded demo.

Run with the Chatterbox venv:

    C:\\Users\\vikk\\AppData\\Local\\Temp\\chatterbox-venv\\Scripts\\python.exe tools\\chatterbox_tts_server.py

The demo posts {"text": "...", "voice": "tara"} to /tts and receives a 24 kHz
mono int16 WAV. The voice is cloned from a synthetic Piper reference clip in
assets/audio/voices/. Orpheus expression tags such as <sigh> are stripped here
because Chatterbox would read them aloud.
"""

import io
import logging
import os
import re
import sys
import threading
import time
import wave
from contextlib import asynccontextmanager

import numpy as np
import uvicorn
from fastapi import FastAPI, HTTPException
from fastapi.responses import Response
from pydantic import BaseModel
from chatterbox.tts import ChatterboxTTS

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TAG_RE = re.compile(
    r"<\s*(sigh|chuckle|laugh|gasp|cough|sniffle|groan|yawn)\s*>",
    re.IGNORECASE,
)
LOAD_TIMEOUT_S = 300

# Both names map to a synthetic reference clip. tara/dan keep the demo's old
# voice names working. The prober clone uses the 22.05 kHz Piper Ryan sample.
VOICES = {
    "tara": "priya.wav",
    "priya": "priya.wav",
    "neha": "neha.wav",
    "dan": "prober-ryan.wav",
    "prober": "prober-ryan.wav",
    "suresh": "suresh.wav",
}

logging.basicConfig(
    level=logging.INFO,
    format="[chatterbox-tts] %(levelname)s %(message)s",
    stream=sys.stdout,
)
log = logging.getLogger("chatterbox-tts")

PORT = int(os.environ.get("CHATTERBOX_PORT", "11500"))
DEVICE = os.environ.get("CHATTERBOX_DEVICE", "cuda")
EXAGGERATION = float(os.environ.get("CHATTERBOX_EXAGGERATION", "0.5"))
CFG_WEIGHT = float(os.environ.get("CHATTERBOX_CFG", "0.5"))

model = None
model_error = None
ready = threading.Event()
synthesis_lock = threading.Lock()


@asynccontextmanager
async def lifespan(_app: FastAPI):
    threading.Thread(target=load_model, name="chatterbox-load", daemon=True).start()
    yield


app = FastAPI(title="seedha chatterbox tts", lifespan=lifespan)


class TtsRequest(BaseModel):
    text: str
    voice: str = "tara"


def voice_path(name: str) -> str:
    if name not in VOICES:
        raise HTTPException(
            status_code=400,
            detail=f"unknown voice {name!r}; use one of {', '.join(VOICES)}",
        )
    path = os.environ.get(
        f"CHATTERBOX_VOICE_{name.upper()}",
        os.path.join(ROOT, "assets", "audio", "voices", VOICES[name]),
    )
    if not os.path.isfile(path):
        raise HTTPException(status_code=503, detail=f"reference clip missing: {path}")
    return path


def spoken_text(text: str) -> str:
    return " ".join(TAG_RE.sub(" ", text).split())


def load_model():
    global model, model_error
    started = time.monotonic()
    log.info("loading Chatterbox 0.5B device=%s", DEVICE)
    try:
        model = ChatterboxTTS.from_pretrained(device=DEVICE)
    except Exception as error:
        model_error = repr(error)
        log.exception("the model failed to load")
        return

    ready.set()
    log.info(
        "model ready in %.1fs at %d Hz; listening on 127.0.0.1:%d",
        time.monotonic() - started,
        model.sr,
        PORT,
    )


def wav_bytes(samples: np.ndarray, sample_rate: int) -> bytes:
    pcm = np.asarray(samples)
    if pcm.dtype != np.int16:
        if np.issubdtype(pcm.dtype, np.floating):
            pcm = (np.clip(pcm, -1.0, 1.0) * 32767.0).astype(np.int16)
        else:
            pcm = pcm.astype(np.int16)
    pcm = pcm.reshape(-1)

    buffer = io.BytesIO()
    with wave.open(buffer, "wb") as wav:
        wav.setnchannels(1)
        wav.setsampwidth(2)
        wav.setframerate(sample_rate)
        wav.writeframes(pcm.tobytes())
    return buffer.getvalue()


@app.get("/health")
def health():
    if model_error is not None:
        raise HTTPException(status_code=503, detail=model_error)
    if not ready.is_set():
        return {"status": "loading"}
    return {"status": "ok"}


@app.post("/tts")
def tts(request: TtsRequest):
    path = voice_path(request.voice)
    text = spoken_text(request.text or "")
    if not text:
        raise HTTPException(status_code=400, detail="text is required")

    if not ready.wait(timeout=LOAD_TIMEOUT_S):
        raise HTTPException(status_code=503, detail="the model is still loading")

    started = time.monotonic()
    with synthesis_lock:
        samples = model.generate(
            text,
            audio_prompt_path=path,
            exaggeration=EXAGGERATION,
            cfg_weight=CFG_WEIGHT,
        )
    audio = wav_bytes(samples.cpu().numpy(), model.sr)
    seconds = int(samples.numel()) / float(model.sr)
    log.info(
        "voice=%s chars=%d audio=%.2fs synth=%.2fs",
        request.voice,
        len(text),
        seconds,
        time.monotonic() - started,
    )
    return Response(content=audio, media_type="audio/wav")


if __name__ == "__main__":
    uvicorn.run(app, host="127.0.0.1", port=PORT, log_level="warning")
