#!/usr/bin/env python3
"""Regenerate the two recorded IVR menus and their transcript check.

The clips are synthetic Piper audio, not a carrier recording. This script is
the reproducible path for the menu text, the WAVs, clips.json, and asr.json:

    python tools/generate_ivr_audio.py
    python tools/generate_ivr_audio.py --asr http://127.0.0.1:11436

Piper and the voice are local files. The ASR step uses the Qwen3-ASR server's
OpenAI-compatible audio input. Standard library only.
"""

from __future__ import annotations

import argparse
import base64
import json
import struct
import subprocess
import sys
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

MENUS = {
    "ivr-root": (
        "Thank you for calling Airtel customer care. "
        "For new connections, press 1. "
        "For existing services, press 2. "
        "For billing and payments, press 3. "
        "For recharge and plans, press 4. "
        "For broadband and internet, press 5. "
        "For DTH and TV, press 6. "
        "For complaint status, press 7. "
        "For change of address, press 8. "
        "To repeat this menu, press 9."
    ),
    "ivr-technical": (
        "For mobile services, press 1. "
        "For broadband technical support, press 2. "
        "For DTH and TV, press 3. "
        "For billing and payments, press 4. "
        "For new connection status, press 5. "
        "For complaint status, press 6. "
        "For change of address or plan, press 7. "
        "For service requests, press 8. "
        "To repeat this menu, press 9."
    ),
    "ivr-retention": (
        "For cancellations, press 1. "
        "For plan changes, press 2. "
        "For billing, press 3. "
        "To repeat this menu, press 9."
    ),
    "ivr-sales": (
        "For a new broadband connection, press 1. "
        "For new connection status, press 2. "
        "For a new DTH connection, press 3. "
        "To repeat this menu, press 9."
    ),
    "ivr-billing": (
        "For a billing dispute, press 1. "
        "For payment issues, press 2. "
        "For a duplicate charge, press 3. "
        "To repeat this menu, press 9."
    ),
    "ivr-complaint": (
        "For complaint status, press 1. "
        "To escalate a complaint, press 2. "
        "To repeat this menu, press 9."
    ),
}


def wav_duration_ms(path: Path) -> int:
    data = path.read_bytes()
    if len(data) < 12 or data[0:4] != b"RIFF" or data[8:12] != b"WAVE":
        raise ValueError(f"{path} is not a WAV")
    offset = 12
    byte_rate = None
    data_size = None
    while offset + 8 <= len(data):
        chunk = data[offset : offset + 4]
        size = struct.unpack("<I", data[offset + 4 : offset + 8])[0]
        start = offset + 8
        end = start + size
        if end > len(data):
            break
        if chunk == b"fmt " and size >= 12:
            byte_rate = struct.unpack("<I", data[start + 8 : start + 12])[0]
        elif chunk == b"data":
            data_size = size
        offset = end + (size & 1)
    if not byte_rate or data_size is None:
        raise ValueError(f"{path} has no usable WAV header")
    return data_size * 1000 // byte_rate


def speak(piper: Path, voice: Path, text: str, out: Path) -> None:
    result = subprocess.run(
        [str(piper), "--model", str(voice), "--output_file", str(out)],
        input=text.encode("utf-8"),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    if result.returncode != 0:
        raise RuntimeError(f"piper failed for {out.name}: {result.stderr.decode(errors='replace')}")
    if not out.is_file() or out.stat().st_size == 0:
        raise RuntimeError(f"piper wrote no audio for {out.name}")


def transcribe(url: str, wav: Path) -> str:
    audio = base64.b64encode(wav.read_bytes()).decode()
    body = {
        "model": "qwen3-asr-0.6b",
        "messages": [
            {
                "role": "user",
                "content": [
                    {"type": "text", "text": "Transcribe the speech exactly."},
                    {"type": "input_audio", "input_audio": {"data": audio, "format": "wav"}},
                ],
            }
        ],
        "temperature": 0,
        "max_tokens": 512,
    }
    request = urllib.request.Request(
        url.rstrip("/") + "/v1/chat/completions",
        data=json.dumps(body).encode(),
        headers={"content-type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=300) as response:
        payload = json.load(response)
    return payload["choices"][0]["message"]["content"].strip()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--piper", type=Path, default=Path(r"C:\Users\vikk\piper\piper\piper.exe"))
    parser.add_argument(
        "--voice",
        type=Path,
        default=Path(r"C:\Users\vikk\piper\voices\en_US-lessac-medium.onnx"),
    )
    parser.add_argument("--audio-dir", type=Path, default=ROOT / "assets" / "audio")
    parser.add_argument("--asr", help="Qwen3-ASR base URL, for example http://127.0.0.1:11436")
    args = parser.parse_args()

    clips_path = args.audio_dir / "clips.json"
    book = json.loads(clips_path.read_text(encoding="utf-8"))
    by_id = {clip["id"]: clip for clip in book["clips"]}
    asr_path = args.audio_dir / "asr.json"
    asr = json.loads(asr_path.read_text(encoding="utf-8-sig")) if asr_path.is_file() else {}

    for clip_id, text in MENUS.items():
        clip = by_id[clip_id]
        out = args.audio_dir / clip["file"]
        speak(args.piper, args.voice, text, out)
        clip["text"] = text
        clip["ms"] = wav_duration_ms(out)
        print(f"{clip_id}: {clip['ms']} ms -> {out}")
        if args.asr:
            asr[clip_id] = transcribe(args.asr, out)
            print(f"{clip_id} asr: {asr[clip_id]}")

    clips_path.write_text(json.dumps(book, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    if args.asr:
        asr_path.write_text(json.dumps(asr, indent=4, ensure_ascii=False) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
