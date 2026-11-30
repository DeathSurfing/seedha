"""Local Orpheus 3B text-to-speech sidecar for the recorded demo.

Run with the Orpheus venv:

    C:\\Users\\vikk\\AppData\\Local\\Temp\\orpheus-venv\\Scripts\\python.exe tools\\orpheus_tts_server.py

The demo posts {"text": "...", "voice": "tara"} to /tts and receives a 24 kHz
mono int16 WAV. Expression tags such as <sigh> stay in the text; Orpheus
performs them as sound.
"""

import io
import os
import sys
import threading
import time
import wave
from contextlib import asynccontextmanager

DLL_DIR = os.environ.get("LLAMA_CPP_DLL_DIR", r"C:\Users\vikk\llama.cpp\b12814")
if os.path.isdir(DLL_DIR):
    os.environ["PATH"] = DLL_DIR + os.pathsep + os.environ.get("PATH", "")
os.environ.setdefault("HF_HUB_DISABLE_SYMLINKS_WARNING", "1")

import logging

import numpy as np
import uvicorn
from fastapi import FastAPI, HTTPException
from fastapi.responses import Response
from pydantic import BaseModel
from orpheus_cpp import OrpheusCpp

VOICES = ("tara", "leah", "jess", "leo", "dan", "mia", "zac", "zoe")
# The demo's role names map onto the closest Orpheus voice.
VOICE_ALIASES = {
    "priya": "tara",
    "prober": "dan",
    "neha": "zoe",
    "suresh": "leo",
}
SAMPLE_RATE = 24_000
LOAD_TIMEOUT_S = 300

logging.basicConfig(
    level=logging.INFO,
    format="[orpheus-tts] %(levelname)s %(message)s",
    stream=sys.stdout,
)
log = logging.getLogger("orpheus-tts")

PORT = int(os.environ.get("ORPHEUS_PORT", "11500"))
LANG = os.environ.get("ORPHEUS_MODEL_LANG", "en")
GPU_LAYERS = int(os.environ.get("ORPHEUS_GPU_LAYERS", "99"))

model = None
model_error = None
ready = threading.Event()
synthesis_lock = threading.Lock()


@asynccontextmanager
async def lifespan(_app: FastAPI):
    threading.Thread(target=load_model, name="orpheus-load", daemon=True).start()
    yield


app = FastAPI(title="seedha orpheus tts", lifespan=lifespan)


class TtsRequest(BaseModel):
    text: str
    voice: str = "tara"


def load_model():
    global model, model_error
    started = time.monotonic()
    log.info(
        "loading Orpheus 3B lang=%s gpu_layers=%d dll_dir=%s",
        LANG,
        GPU_LAYERS,
        DLL_DIR,
    )
    try:
        model = OrpheusCpp(lang=LANG, n_gpu_layers=GPU_LAYERS, verbose=False)
    except Exception as error:
        model_error = repr(error)
        log.exception("the model failed to load")
        return

    ready.set()
    log.info("model ready in %.1fs; listening on 127.0.0.1:%d", time.monotonic() - started, PORT)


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
    text = request.text.strip() if request.text else ""
    if not text:
        raise HTTPException(status_code=400, detail="text is required")
    if request.voice not in VOICES and request.voice not in VOICE_ALIASES:
        raise HTTPException(
            status_code=400,
            detail=f"unknown voice {request.voice!r}; use one of {', '.join(VOICES)}",
        )

    if not ready.wait(timeout=LOAD_TIMEOUT_S):
        raise HTTPException(status_code=503, detail="the model is still loading")

    voice_id = VOICE_ALIASES.get(request.voice, request.voice)
    started = time.monotonic()
    with synthesis_lock:
        sample_rate, samples = model.tts(text, {"voice_id": voice_id})
    audio = wav_bytes(samples, sample_rate)
    seconds = len(samples.reshape(-1)) / float(sample_rate)
    log.info(
        "voice=%s audio=%.2fs synth=%.2fs",
        voice_id,
        seconds,
        time.monotonic() - started,
    )
    return Response(content=audio, media_type="audio/wav")


if __name__ == "__main__":
    uvicorn.run(app, host="127.0.0.1", port=PORT, log_level="warning")
