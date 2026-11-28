#!/usr/bin/env python3
"""Build and freeze the labelled detector boundary set.

The set is built once from generated TTS, the recorded IVR, the hold music,
silence, and low noise. Every speech and music interval is known exactly from
the concatenation, so the eval never has to trust a model's own labels.
"""

from __future__ import annotations

import base64
import hashlib
import json
import os
import sys
import time
import urllib.request
from pathlib import Path

import numpy as np
import soundfile as sf
import soxr

ROOT = Path(__file__).resolve().parents[2]
AUDIO = ROOT / "assets" / "audio"
OUT = Path(__file__).resolve().parent / "fixtures"
CLIPS = OUT / "clips"
TTS_URL = os.environ.get("TTS_URL", "http://127.0.0.1:11500")
SR = 16_000

TTS = {
    "neha-greeting": "Hello, this is Neha from Airtel front office. I am an AI assistant. How can I help you today?",
    "priya-greeting": "Hello, this is Priya from Airtel broadband technical. I am an AI assistant. Can I have the registered mobile number, and has the router been restarted?",
    "suresh-first": "Hi, this is Suresh from billing and retention.",
    "suresh-second": "Uh, let me pull that up. The three-day credit is approved, reference C R three day four eight two one.",
    "caller-issue": "The customer's Airtel broadband has been down for three days, and the router shows a red light. Can you get it fixed?",
    "caller-mobile": "The registered mobile number is nine eight one two three, four five six seven eight. The customer has restarted the router twice.",
    "caller-credit": "Thank you, Priya. Please issue the three-day credit.",
    "caller-thanks": "Thanks, Suresh. Everything is confirmed. Have a good day.",
    "barge": "Sorry, one moment, can I add something?",
    "care-line-test": "The line test shows a fault on the line. The engineer can visit tomorrow between ten and twelve. Does that work?",
    "vocals": "La la la, mm, la la la, mm, la la la.",
    "backchannel": "Mm-hmm.",
}

VOICES = {
    "neha-greeting": "neha",
    "priya-greeting": "priya",
    "suresh-first": "suresh",
    "suresh-second": "suresh",
    "caller-issue": "prober",
    "caller-mobile": "prober",
    "caller-credit": "prober",
    "caller-thanks": "prober",
    "barge": "prober",
    "care-line-test": "priya",
    "vocals": "neha",
    "backchannel": "prober",
}


def tts(text: str, voice: str) -> np.ndarray:
    body = json.dumps({"text": text, "voice": voice}).encode()
    request = urllib.request.Request(
        f"{TTS_URL.rstrip('/')}/tts",
        data=body,
        headers={"content-type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=180) as response:
        payload = response.read()
    temp = OUT / "tts-temp.wav"
    temp.write_bytes(payload)
    data, rate = sf.read(temp, dtype="float32")
    temp.unlink(missing_ok=True)
    if data.ndim > 1:
        data = data.mean(axis=1)
    if rate != SR:
        data = soxr.resample(data, rate, SR)
    peak = float(np.max(np.abs(data))) or 1.0
    return (data / peak * 0.9).astype(np.float32)


def trim(audio: np.ndarray, threshold: float = 0.002) -> np.ndarray:
    """Trims leading and trailing near-silence so the true speech interval is exact."""
    if len(audio) == 0:
        return audio
    loud = np.where(np.abs(audio) > threshold)[0]
    if len(loud) == 0:
        return audio
    start = max(0, int(loud[0]) - SR // 20)
    end = min(len(audio), int(loud[-1]) + SR // 20)
    return audio[start:end]


def load(path: Path) -> np.ndarray:
    data, rate = sf.read(path, dtype="float32")
    if data.ndim > 1:
        data = data.mean(axis=1)
    if rate != SR:
        data = soxr.resample(data, rate, SR)
    peak = float(np.max(np.abs(data))) or 1.0
    return (data / peak * 0.9).astype(np.float32)


def silence(ms: int) -> np.ndarray:
    return np.zeros(SR * ms // 1000, dtype=np.float32)


def hold(ms: int, start_ms: int = 5_000) -> np.ndarray:
    clip = load(AUDIO / "hold.wav")
    start = min(len(clip), start_ms * SR // 1000)
    music = clip[start:]
    need = SR * ms // 1000
    if len(music) == 0:
        return np.zeros(need, dtype=np.float32)
    repeats = need // len(music) + 1
    return np.tile(music, repeats)[:need].astype(np.float32)


def noise(ms: int, amplitude: float, seed: int) -> np.ndarray:
    rng = np.random.default_rng(seed)
    n = SR * ms // 1000
    return (rng.normal(0, amplitude, n)).astype(np.float32)


def hum(ms: int) -> np.ndarray:
    t = np.arange(SR * ms // 1000) / SR
    return (0.008 * np.sin(2 * np.pi * 50 * t)).astype(np.float32)


def dtmf(digit: str = "2", ms: int = 200) -> np.ndarray:
    pairs = {"1": (697, 1209), "2": (697, 1336), "3": (697, 1477)}
    low, high = pairs[digit]
    t = np.arange(SR * ms // 1000) / SR
    tone = (np.sin(2 * np.pi * low * t) + np.sin(2 * np.pi * high * t)) / 2
    return (0.2 * tone).astype(np.float32)


def overlay(bed: np.ndarray, voice: np.ndarray, start_ms: int, gain: float = 0.8) -> np.ndarray:
    out = bed.copy()
    start = SR * start_ms // 1000
    need = start + len(voice)
    if need > len(out):
        out = np.concatenate([out, np.zeros(need - len(out), dtype=np.float32)])
    out[start:need] += voice * gain
    return out


def write(name: str, samples: np.ndarray) -> None:
    sf.write(OUT / name, np.clip(samples, -1, 1), SR, subtype="PCM_16")


def append(parts: list[np.ndarray]) -> np.ndarray:
    return np.concatenate(parts) if parts else np.zeros(0, dtype=np.float32)


def interval(start_ms: int, ms: int) -> dict:
    return {"start_ms": start_ms, "end_ms": start_ms + ms}


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    CLIPS.mkdir(parents=True, exist_ok=True)

    speech = {}
    for name, text in TTS.items():
        print("tts", name)
        audio = trim(tts(text, VOICES[name]))
        speech[name] = audio
        write(f"clips/{name}.wav", audio)

    recordings = {
        "ivr-root": trim(load(AUDIO / "ivr-root.wav")),
        "ivr-technical": trim(load(AUDIO / "ivr-technical.wav")),
        "hold": hold(10_000),
        "silence": silence(3_000),
        "noise-low": noise(3_000, 0.002, 11),
        "noise-mid": noise(3_000, 0.01, 12),
        "hum": hum(3_000),
    }
    for name, audio in recordings.items():
        write(f"clips/{name}.wav", audio)
        speech[name] = audio

    segments: list[dict] = []

    def add(
        name: str,
        parts: list[np.ndarray],
        kind: str,
        speech_intervals: list[dict],
        music_intervals: list[dict],
        turn_expected: bool,
        near_speech: list[dict] | None = None,
        note: str = "",
        condition: str | None = None,
    ) -> None:
        audio = append(parts)
        write(f"{name}.wav", audio)
        segments.append(
            {
                "id": name,
                "file": f"{name}.wav",
                "kind": kind,
                "condition": condition or kind,
                "speech": speech_intervals,
                "music": music_intervals,
                "turn_expected": turn_expected,
                "near_speech": near_speech or [],
                "note": note,
            }
        )

    # Hold music, three lengths.
    for index, ms in enumerate([4_000, 8_000, 12_000], start=1):
        music = hold(ms)
        add(
            f"hold-{index}",
            [music, silence(1_000)],
            "hold",
            [],
            [interval(0, ms)],
            False,
            note="hold music from the music bed",
        )

    # Two recorded IVR prompts.
    add(
        "ivr-root",
        [silence(300), recordings["ivr-root"], silence(800)],
        "speech",
        [interval(300, len(recordings["ivr-root"]) * 1000 // SR)],
        [],
        True,
        note="recorded root menu",
    )
    add(
        "ivr-technical",
        [silence(300), recordings["ivr-technical"], silence(800)],
        "speech",
        [interval(300, len(recordings["ivr-technical"]) * 1000 // SR)],
        [],
        True,
        note="recorded technical menu",
    )

    # Generated care and caller speech.
    for name in [
        "neha-greeting",
        "priya-greeting",
        "suresh-first",
        "suresh-second",
        "caller-issue",
        "caller-mobile",
        "caller-credit",
        "caller-thanks",
        "barge",
        "care-line-test",
    ]:
        audio = speech[name]
        ms = len(audio) * 1000 // SR
        add(
            f"speech-{name}",
            [silence(300), audio, silence(900)],
            "speech",
            [interval(300, ms)],
            [],
            True,
            note=f"generated {name}",
        )

    # Silence and low noise.
    add("silence-plain", [silence(3_000)], "silence", [], [], False)
    add("silence-short", [silence(1_000)], "silence", [], [], False)
    add("noise-low", [recordings["noise-low"]], "silence", [], [], False)
    add("noise-mid", [recordings["noise-mid"]], "silence", [], [], False)
    add("hum", [recordings["hum"]], "silence", [], [], False)

    # Turn boundaries: two speech runs with a known silence.
    add(
        "turn-600",
        [
            silence(200),
            speech["caller-issue"],
            silence(600),
            speech["caller-mobile"],
            silence(1_200),
        ],
        "speech",
        [
            interval(200, len(speech["caller-issue"]) * 1000 // SR),
            interval(
                200
                + len(speech["caller-issue"]) * 1000 // SR
                + 600,
                len(speech["caller-mobile"]) * 1000 // SR,
            ),
        ],
        [],
        True,
        note="600 ms mid-turn pause",
    )
    add(
        "turn-1200",
        [
            silence(200),
            speech["priya-greeting"],
            silence(1_200),
            speech["caller-mobile"],
            silence(1_200),
        ],
        "speech",
        [
            interval(200, len(speech["priya-greeting"]) * 1000 // SR),
            interval(
                200
                + len(speech["priya-greeting"]) * 1000 // SR
                + 1_200,
                len(speech["caller-mobile"]) * 1000 // SR,
            ),
        ],
        [],
        True,
        note="1.2 s turn gap",
    )

    # The human mid-turn pause: 800 ms between the two Suresh segments.
    first = speech["suresh-first"]
    second = speech["suresh-second"]
    add(
        "human-pause",
        [silence(200), first, silence(800), second, silence(1_200)],
        "speech",
        [
            interval(200, len(first) * 1000 // SR),
            interval(200 + len(first) * 1000 // SR + 800, len(second) * 1000 // SR),
        ],
        [],
        True,
        note="human greeting with an 800 ms mid-turn pause",
    )

    # Hold transitions.
    add(
        "hold-to-speech",
        [hold(4_000), speech["neha-greeting"], silence(1_200)],
        "hold",
        [interval(4_000, len(speech["neha-greeting"]) * 1000 // SR)],
        [interval(0, 4_000)],
        False,
        note="hold music then a greeting",
    )
    add(
        "speech-to-hold",
        [silence(200), speech["caller-credit"], hold(4_000), silence(1_000)],
        "hold",
        [interval(200, len(speech["caller-credit"]) * 1000 // SR)],
        [interval(200 + len(speech["caller-credit"]) * 1000 // SR, 4_000)],
        False,
        note="speech then hold music",
    )

    # Barge-in: the far end starts while the near end is still speaking. The
    # detector hears the far-end tap, so the audio is the far-end barge clip.
    near_start = 200
    near_end = near_start + 3_000
    far_start = 1_000
    add(
        "barge-in",
        [silence(far_start), speech["barge"], silence(1_500)],
        "speech",
        [interval(far_start, len(speech["barge"]) * 1000 // SR)],
        [],
        False,
        near_speech=[{"start_ms": near_start, "end_ms": near_end}],
        note="far-end barge-in over a near-end line",
        condition="barge-in",
    )

    # More negative and mixed boundaries.
    add(
        "hold-silence",
        [hold(3_000), silence(3_000)],
        "hold",
        [],
        [interval(0, 3_000)],
        False,
        note="hold music then silence",
    )
    add(
        "speech-noise",
        [silence(200), speech["caller-thanks"], noise(2_000, 0.003, 21)],
        "speech",
        [interval(200, len(speech["caller-thanks"]) * 1000 // SR)],
        [],
        True,
        note="speech over low noise",
    )
    add(
        "long-gap",
        [silence(200), speech["care-line-test"], silence(2_500)],
        "speech",
        [interval(200, len(speech["care-line-test"]) * 1000 // SR)],
        [],
        True,
        note="long trailing silence",
    )
    add(
        "two-holds",
        [hold(3_000), silence(1_000), hold(3_000), silence(1_000)],
        "hold",
        [],
        [interval(0, 3_000), interval(4_000, 3_000)],
        False,
        note="two hold runs",
    )
    add(
        "quiet-speech",
        [silence(200), speech["suresh-first"] * 0.18, silence(1_000)],
        "speech",
        [interval(200, len(speech["suresh-first"]) * 1000 // SR)],
        [],
        True,
        note="quiet human speech",
    )
    add(
        "speech-then-no-turn",
        [silence(200), speech["caller-mobile"], silence(1_200)],
        "speech",
        [interval(200, len(speech["caller-mobile"]) * 1000 // SR)],
        [],
        True,
        note="one caller turn",
    )

    # The hard conditions. The true intervals are still exact from the
    # concatenation; the audio is a mix only where a condition needs it.
    line = speech["care-line-test"]
    bed = hold(6_000)
    mixed = overlay(bed, line, 1_200, 0.8)
    add(
        "hard-speech-over-music",
        [mixed, silence(1_000)],
        "hold",
        [interval(1_200, len(line) * 1000 // SR)],
        [interval(0, 6_000)],
        True,
        note="care speech over the hold music bed",
        condition="speech-over-music",
    )

    vocals = speech["vocals"]
    mixed = overlay(hold(6_000), vocals, 1_200, 0.6)
    add(
        "hard-music-vocals",
        [mixed, silence(1_000)],
        "hold",
        [interval(1_200, len(vocals) * 1000 // SR)],
        [interval(0, 6_000)],
        False,
        note="hold music with a synthetic vocal line",
        condition="music-vocals",
    )

    quiet = speech["caller-issue"] * 0.125
    add(
        "hard-quiet-18db",
        [silence(300), quiet, silence(1_000)],
        "speech",
        [interval(300, len(quiet) * 1000 // SR)],
        [],
        True,
        note="speech at about -18 dBFS",
        condition="quiet-18db",
    )

    clipped = np.clip(speech["priya-greeting"], -0.25, 0.25)
    add(
        "hard-clipped",
        [silence(300), clipped, silence(1_000)],
        "speech",
        [interval(300, len(clipped) * 1000 // SR)],
        [],
        True,
        note="hard-clipped speech",
        condition="clipped",
    )

    a = speech["caller-issue"]
    backchannel = speech["backchannel"][: SR * 300 // 1000]
    b = speech["caller-mobile"]
    i1 = 200
    i2 = i1 + len(a) * 1000 // SR + 300
    i3 = i2 + len(backchannel) * 1000 // SR + 300
    add(
        "hard-backchannel-300",
        [
            silence(200),
            a,
            silence(300),
            backchannel,
            silence(300),
            b,
            silence(1_200),
        ],
        "speech",
        [
            interval(i1, len(a) * 1000 // SR),
            interval(i2, len(backchannel) * 1000 // SR),
            interval(i3, len(b) * 1000 // SR),
        ],
        [],
        True,
        note="300 ms backchannel followed by a continuation",
        condition="backchannel-300",
    )

    for pause in (600, 900, 1_200):
        i1 = 200
        i2 = i1 + len(first) * 1000 // SR + pause
        add(
            f"hard-human-pause-{pause}",
            [silence(200), first, silence(pause), second, silence(1_200)],
            "speech",
            [
                interval(i1, len(first) * 1000 // SR),
                interval(i2, len(second) * 1000 // SR),
            ],
            [],
            True,
            note=f"human pause at {pause} ms",
            condition=f"human-pause-{pause}",
        )

    add(
        "hard-dtmf",
        [silence(300), dtmf("2", 200), silence(1_200)],
        "silence",
        [],
        [],
        False,
        note="200 ms DTMF tone",
        condition="dtmf",
    )

    cross = overlay(hold(3_000), line, 2_800, 0.8)
    add(
        "hard-crossfade-200",
        [cross, silence(1_000)],
        "hold",
        [interval(2_800, len(line) * 1000 // SR)],
        [interval(0, 3_000)],
        True,
        note="music-to-speech crossfade with a 200 ms overlap",
        condition="crossfade-200",
    )

    add(
        "hard-noise-burst",
        [silence(300), noise(300, 0.05, 31), silence(1_200)],
        "silence",
        [],
        [],
        False,
        note="300 ms noise burst",
        condition="noise-burst",
    )

    add(
        "hard-barge-in-2",
        [silence(1_000), line, silence(1_500)],
        "speech",
        [interval(1_000, len(line) * 1000 // SR)],
        [],
        False,
        near_speech=[{"start_ms": 200, "end_ms": 3_200}],
        note="second far-end barge-in over a near-end line",
        condition="barge-in-2",
    )

    manifest = {
        "frozen_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "sample_rate": SR,
        "segments": segments,
    }
    (OUT / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")

    hashes = {}
    for path in sorted(OUT.glob("*.wav")):
        hashes[path.name] = hashlib.sha256(path.read_bytes()).hexdigest()
    (OUT / "hashes.json").write_text(json.dumps(hashes, indent=2) + "\n", encoding="utf-8")

    print(f"wrote {len(segments)} segments to {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
