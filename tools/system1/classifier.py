"""System 1 audio classifier: Silero VAD plus YAMNet music tagging.

The classifier is intentionally small and local. YAMNet runs on TensorFlow CPU
from the TF Hub cache; Silero VAD runs on Torch CPU from the pip package. No
network is used after the one-time model cache exists.
"""

from __future__ import annotations

import csv
import os
import time
from dataclasses import dataclass, field
from typing import Any

import numpy as np

os.environ.setdefault("TF_CPP_MIN_LOG_LEVEL", "3")

SAMPLE_RATE = 16_000
FRAME_MS = 20
FRAME_SAMPLES = SAMPLE_RATE * FRAME_MS // 1000  # 320
WINDOW_MS = 960
WINDOW_SAMPLES = SAMPLE_RATE * WINDOW_MS // 1000

MUSIC_CLASSES = {
    "Music",
    "Musical instrument",
    "Musical ensemble",
    "Singing",
    "Electronic music",
    "Pop music",
    "Rock music",
    "Hip hop music",
    "Jazz",
    "Classical music",
    "Folk music",
    "Country",
    "Reggae",
    "Blues",
    "Soul music",
    "Funk",
    "Punk rock",
    "Heavy metal",
    "Percussion",
    "Guitar",
    "Piano",
    "Keyboard (musical)",
    "Bass guitar",
    "Drum",
    "Synthesizer",
    "Singing bowl",
}

MUSIC_CONFIDENCE = float(os.environ.get("SYSTEM1_MUSIC_CONFIDENCE", "0.2"))
MUSIC_WINDOWS = int(os.environ.get("SYSTEM1_MUSIC_WINDOWS", "2"))
VAD_THRESHOLD = float(os.environ.get("SYSTEM1_VAD_THRESHOLD", "0.5"))
HOP_MS = int(os.environ.get("SYSTEM1_HOP_MS", "240"))
HOP_SAMPLES = SAMPLE_RATE * HOP_MS // 1000


@dataclass
class Frame:
    t_ms: int
    speech: float
    music: float
    silence: float
    energy: float

    def as_dict(self) -> dict[str, Any]:
        return {
            "t_ms": self.t_ms,
            "speech": round(self.speech, 5),
            "music": round(self.music, 5),
            "silence": round(self.silence, 5),
            "energy": round(self.energy, 5),
        }


@dataclass
class MusicWindow:
    start_ms: int
    end_ms: int
    music: float
    model: str

    def as_dict(self) -> dict[str, Any]:
        return {
            "start_ms": self.start_ms,
            "end_ms": self.end_ms,
            "music": round(self.music, 5),
            "model": self.model,
        }


@dataclass
class SpeechMark:
    at_ms: int
    kind: str

    def as_dict(self) -> dict[str, Any]:
        return {"at_ms": self.at_ms, "kind": self.kind}


class SileroVad:
    def __init__(self) -> None:
        self.model = None
        self.version = "unavailable"
        self.pending = np.zeros(0, dtype=np.float32)
        try:
            from silero_vad import load_silero_vad

            self.model = load_silero_vad()
            self.version = "silero-vad 6.3"
        except Exception as error:  # pragma: no cover - startup diagnostic
            print(f"silero VAD unavailable: {error}")

    def reset(self) -> None:
        self.pending = np.zeros(0, dtype=np.float32)
        if self.model is not None:
            try:
                self.model.reset_states()
            except Exception:
                pass

    def probabilities(self, samples: np.ndarray) -> list[tuple[int, float]]:
        """Returns (sample_offset, speech_probability) per 512-sample block."""
        if self.model is None:
            return []
        import torch

        data = np.concatenate([self.pending, samples.astype(np.float32)])
        blocks = []
        offset = 0
        while offset + 512 <= len(data):
            chunk = torch.from_numpy(data[offset : offset + 512])
            with torch.no_grad():
                probability = float(self.model(chunk, SAMPLE_RATE).item())
            blocks.append((offset, probability))
            offset += 512
        self.pending = data[offset:].copy()
        return blocks


class YamnetMusic:
    license = "Apache-2.0 (AudioSet)"
    name = "YAMNet"

    def __init__(self) -> None:
        import tensorflow as tf
        import tensorflow_hub as hub

        self.tf = tf
        self.model = hub.load("https://tfhub.dev/google/yamnet/1")
        class_map = self.model.class_map_path().numpy().decode()
        self.class_names: list[str] = []
        with open(class_map, newline="", encoding="utf-8") as handle:
            for row in csv.DictReader(handle):
                self.class_names.append(row["display_name"])
        self.music_indices = [
            index
            for index, name in enumerate(self.class_names)
            if name in MUSIC_CLASSES
        ]
        self.loaded_at = time.time()

    def score(self, window: np.ndarray) -> float:
        import numpy as _np

        audio = _np.asarray(window, dtype=_np.float32)
        scores, _embedding, _spectrogram = self.model(audio)
        values = scores.numpy()
        if values.size == 0:
            return 0.0
        # The last row is the newest 0.96 s window.
        row = values[-1]
        return float(max(row[index] for index in self.music_indices))

    def size_mb(self) -> float:
        return 4.0


class PannsMusic:
    license = "Apache-2.0 (AudioSet)"
    name = "PANNs CNN14"

    def __init__(self) -> None:
        from panns_inference import AudioTagging, labels

        self.model = AudioTagging(checkpoint_path=None, device="cpu")
        self.labels = labels
        self.music_indices = [
            index for index, label in enumerate(labels) if label in MUSIC_CLASSES
        ]

    def score(self, window: np.ndarray) -> float:
        import soxr

        audio = soxr.resample(window, SAMPLE_RATE, 32_000)
        clipwise, _ = self.model.inference(audio[None, :])
        row = clipwise[0]
        return float(max(row[index] for index in self.music_indices))

    def size_mb(self) -> float:
        return 320.0


def load_music_model() -> Any:
    try:
        return YamnetMusic()
    except Exception as error:  # pragma: no cover - startup diagnostic
        print(f"YAMNet unavailable: {error}")
        try:
            return PannsMusic()
        except Exception as error2:
            print(f"PANNs unavailable: {error2}")
            return None


@dataclass
class Stream:
    stream_id: str
    buffer: np.ndarray = field(default_factory=lambda: np.zeros(0, dtype=np.float32))
    buffer_start_ms: int = 0
    origin_ms: int | None = None
    next_window_ms: int = 0
    windows: list[MusicWindow] = field(default_factory=list)
    confirmed: bool = False
    music_start_ms: int | None = None
    last_music: float = 0.0
    vad: SileroVad = field(default_factory=SileroVad)
    speech_active: bool = False
    speech_marks: list[SpeechMark] = field(default_factory=list)
    frames: int = 0
    frame_latency_ms: float = 0.0
    window_latency_ms: float = 0.0

    def reset(self) -> None:
        self.buffer = np.zeros(0, dtype=np.float32)
        self.buffer_start_ms = 0
        self.origin_ms = None
        self.next_window_ms = 0
        self.windows.clear()
        self.confirmed = False
        self.music_start_ms = None
        self.last_music = 0.0
        self.vad.reset()
        self.speech_active = False
        self.speech_marks.clear()
        self.frames = 0
        self.frame_latency_ms = 0.0
        self.window_latency_ms = 0.0


class Engine:
    def __init__(self) -> None:
        print("loading Silero VAD")
        self.vad_version = SileroVad().version
        print("loading the music tagger")
        self.music = load_music_model()
        self.streams: dict[str, Stream] = {}
        print(
            "system 1 ready:",
            self.music.name if self.music else "no music model",
            f"music_threshold={MUSIC_CONFIDENCE}",
            f"windows={MUSIC_WINDOWS}",
        )

    def stream(self, stream_id: str) -> Stream:
        if stream_id not in self.streams:
            self.streams[stream_id] = Stream(stream_id=stream_id)
        return self.streams[stream_id]

    def reset(self, stream_id: str) -> None:
        self.streams.pop(stream_id, None)

    def health(self) -> dict[str, Any]:
        return {
            "status": "ok",
            "music_model": self.music.name if self.music else "heuristic",
            "music_license": self.music.license if self.music else "none",
            "music_size_mb": self.music.size_mb() if self.music else 0.0,
            "silero": self.vad_version,
            "offline": True,
            "sample_rate": SAMPLE_RATE,
            "frame_ms": FRAME_MS,
            "window_ms": WINDOW_MS,
            "hop_ms": HOP_MS,
            "music_confidence": MUSIC_CONFIDENCE,
            "music_windows": MUSIC_WINDOWS,
        }

    def ingest(self, stream_id: str, start_ms: int, pcm16: bytes) -> dict[str, Any]:
        started = time.perf_counter()
        stream = self.stream(stream_id)
        samples = np.frombuffer(pcm16, dtype="<i2").astype(np.float32) / 32768.0
        if len(samples) == 0:
            return {"frames": [], "windows": [], "speech_marks": []}

        if len(stream.buffer) == 0:
            stream.buffer_start_ms = start_ms
        if stream.origin_ms is None:
            stream.origin_ms = start_ms
            stream.next_window_ms = start_ms + WINDOW_MS
        stream.buffer = np.concatenate([stream.buffer, samples])
        keep = SAMPLE_RATE * 3
        if len(stream.buffer) > keep:
            drop = len(stream.buffer) - keep
            stream.buffer = stream.buffer[drop:]
            stream.buffer_start_ms += drop * 1000 // SAMPLE_RATE

        blocks = stream.vad.probabilities(samples)
        block_probs = [probability for _offset, probability in blocks]

        window_updates = []
        while start_ms + len(samples) * 1000 // SAMPLE_RATE >= stream.next_window_ms:
            end_ms = stream.next_window_ms
            origin = stream.origin_ms or 0
            available_start = max(origin, end_ms - WINDOW_MS)
            offset = (available_start - stream.buffer_start_ms) * SAMPLE_RATE // 1000
            if offset < 0:
                offset = 0
            window = stream.buffer[offset : offset + WINDOW_SAMPLES]
            window_started = time.perf_counter()
            if len(window) >= WINDOW_SAMPLES // 2 and self.music is not None:
                score = self.music.score(window)
            else:
                score = 0.0
            stream.window_latency_ms = (time.perf_counter() - window_started) * 1000
            music_window = MusicWindow(
                start_ms=available_start,
                end_ms=end_ms,
                music=score,
                model=self.music.name if self.music else "heuristic",
            )
            stream.windows.append(music_window)
            window_updates.append(music_window)
            if not stream.confirmed and len(stream.windows) >= MUSIC_WINDOWS:
                recent = stream.windows[-MUSIC_WINDOWS:]
                if all(window.music >= MUSIC_CONFIDENCE for window in recent):
                    stream.confirmed = True
                    stream.music_start_ms = recent[0].start_ms
            stream.next_window_ms += HOP_MS

        frames: list[Frame] = []
        for index in range(0, len(samples), FRAME_SAMPLES):
            t_ms = start_ms + index * 1000 // SAMPLE_RATE
            frame = samples[index : index + FRAME_SAMPLES]
            block_index = min(index // 512, max(0, len(block_probs) - 1))
            speech = block_probs[block_index] if block_probs else 0.0
            energy = float(np.sqrt(np.mean(frame * frame))) if len(frame) else 0.0
            music = stream.last_music
            silence = 1.0 if speech < 0.2 and music < 0.2 else 0.0
            frames.append(
                Frame(
                    t_ms=t_ms,
                    speech=speech,
                    music=music,
                    silence=silence,
                    energy=min(1.0, energy * 4.0),
                )
            )
            if speech >= VAD_THRESHOLD and not stream.speech_active:
                stream.speech_active = True
                stream.speech_marks.append(SpeechMark(at_ms=t_ms, kind="start"))
            elif speech < VAD_THRESHOLD * 0.6 and stream.speech_active:
                stream.speech_active = False
                stream.speech_marks.append(SpeechMark(at_ms=t_ms, kind="end"))

        if stream.windows:
            stream.last_music = stream.windows[-1].music
        if frames:
            stream.frames += len(frames)
            elapsed = (time.perf_counter() - started) * 1000
            stream.frame_latency_ms = elapsed / len(frames)

        return {
            "frames": [frame.as_dict() for frame in frames],
            "windows": [window.as_dict() for window in window_updates],
            "speech_marks": [mark.as_dict() for mark in stream.speech_marks[-8:]],
            "music_confirmed": stream.confirmed,
            "music_start_ms": stream.music_start_ms,
            "frame_latency_ms": round(stream.frame_latency_ms, 4),
            "window_latency_ms": round(stream.window_latency_ms, 4),
            "windows_total": len(stream.windows),
        }


if __name__ == "__main__":
    engine = Engine()
    print(engine.health())
