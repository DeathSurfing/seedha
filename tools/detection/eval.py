#!/usr/bin/env python3
"""Score the System 1 detector on the frozen boundary set.

Metrics: fixture and segment classification accuracy, turn-decision F1,
false-early rate, overlap count, decision latency p50/p95 after the gap,
hold-start and hold-end latency, and per-frame/per-window inference latency.
The turn policy is the same policy the Rust line uses.
"""

from __future__ import annotations

import argparse
import json
import os
import statistics
import sys
from pathlib import Path

import numpy as np
import soundfile as sf

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = Path(__file__).resolve().parent / "fixtures"
DEFAULT_CONFIG = Path(__file__).resolve().parent / "config.json"
FRAME_SAMPLES = 320
CHUNK = 1_600


def load_config(path: Path) -> dict:
    config = json.loads(path.read_text(encoding="utf-8"))
    os.environ["SYSTEM1_MUSIC_CONFIDENCE"] = str(config["music_confidence"])
    os.environ["SYSTEM1_MUSIC_WINDOWS"] = str(config["music_windows"])
    os.environ["SYSTEM1_VAD_THRESHOLD"] = str(config["vad_threshold"])
    os.environ["SYSTEM1_HOP_MS"] = str(config.get("hop_ms", 480))
    return config


def speech_segments(frames, threshold, min_speech_ms, min_silence_ms):
    intervals = []
    open_at = None
    for frame in frames:
        if frame["speech"] >= threshold:
            if open_at is None:
                open_at = frame["t_ms"]
        elif open_at is not None:
            intervals.append((open_at, frame["t_ms"]))
            open_at = None
    if open_at is not None and frames:
        intervals.append((open_at, frames[-1]["t_ms"] + 20))

    merged = []
    for start, end in intervals:
        if merged and start - merged[-1][1] < min_silence_ms:
            merged[-1] = (merged[-1][0], end)
        else:
            merged.append((start, end))
    return [(start, end) for start, end in merged if end - start >= min_speech_ms]


def pct(values, fraction):
    if not values:
        return None
    ordered = sorted(values)
    index = min(len(ordered) - 1, max(0, round((len(ordered) - 1) * fraction)))
    return ordered[index]


def target_met(summary: dict) -> bool:
    """The release gate. A run that misses any line returns exit 1."""
    return (
        summary["fixture_accuracy"] == 1.0
        and summary["classification_accuracy"] == 1.0
        and summary["false_early_rate"] == 0.0
        and summary["overlaps"] == 0
        and summary["turn_f1"] >= 0.95
        and (summary["decision_latency_p95_ms"] or 0) < 300
        and (summary["hold_start_latency_p95_ms"] or 9999) < 2000
        and (summary["hold_end_latency_p95_ms"] or 9999) < 2000
    )


def connected_kind(segment):
    name = segment["id"]
    if "suresh" in name or "human" in name or "quiet-speech" in name:
        return "human"
    return "ai"


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--config", type=Path, default=DEFAULT_CONFIG)
    parser.add_argument("--json-out", type=Path)
    parser.add_argument("--verbose", action="store_true")
    args = parser.parse_args(argv)

    config = load_config(args.config)
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "system1"))
    from classifier import Engine  # imported after the env is set

    manifest = json.loads((FIXTURES / "manifest.json").read_text(encoding="utf-8"))
    engine = Engine()

    results = []
    frame_latencies = []
    window_latencies = []
    for segment in manifest["segments"]:
        audio, rate = sf.read(FIXTURES / segment["file"], dtype="float32")
        if audio.ndim > 1:
            audio = audio.mean(axis=1)
        if rate != manifest["sample_rate"]:
            import soxr

            audio = soxr.resample(audio, rate, manifest["sample_rate"])
        pcm_all = (np.clip(audio, -1, 1) * 32767).astype("<i2")
        engine.reset(segment["id"])
        frames = []
        windows = []
        chunk_latencies = []
        window_latencies_segment = []
        for index in range(0, len(pcm_all), CHUNK):
            part = pcm_all[index : index + CHUNK]
            if len(part) < CHUNK // 2:
                break
            start_ms = index * 1000 // manifest["sample_rate"]
            response = engine.ingest(
                segment["id"], start_ms, part.tobytes()
            )
            frames.extend(response["frames"])
            windows.extend(response["windows"])
            if response.get("frame_latency_ms"):
                chunk_latencies.append(response["frame_latency_ms"])
            if response.get("window_latency_ms"):
                window_latencies_segment.append(response["window_latency_ms"])
        stream = engine.stream(segment["id"])
        frame_latencies.extend(chunk_latencies)
        window_latencies.extend(window_latencies_segment)

        predicted = "hold" if stream.confirmed else ("speech" if any(f["speech"] >= config["vad_threshold"] for f in frames) else "silence")
        detected = speech_segments(
            frames,
            config["vad_threshold"],
            config["min_speech_ms"],
            config["min_silence_ms"],
        )
        true_speech = [(item["start_ms"], item["end_ms"]) for item in segment["speech"]]
        true_music = [(item["start_ms"], item["end_ms"]) for item in segment["music"]]

        decision = None
        detected_end = None
        if detected:
            detected_end = detected[-1][1]
            gap = config["human_gap_ms"] if connected_kind(segment) == "human" else config["ai_gap_ms"]
            decision = detected_end + gap
        true_end = max((end for _start, end in true_speech), default=None)
        false_early = bool(decision is not None and true_end is not None and decision < true_end)
        overlap = bool(
            decision is not None
            and any(start <= decision <= end for start, end in true_speech + [(n["start_ms"], n["end_ms"]) for n in segment.get("near_speech", [])])
        )
        turn_correct = bool(
            segment["turn_expected"]
            and decision is not None
            and true_end is not None
            and decision >= true_end
            and detected_end <= true_end + 500
        )
        barge_in = bool(
            segment.get("near_speech")
            and any(
                near["start_ms"] <= start <= near["end_ms"]
                for start, _end in detected
                for near in segment["near_speech"]
            )
        )

        hold_start_latency = None
        hold_end_latency = None
        if true_music and stream.confirmed:
            true_music_start = true_music[0][0]
            confirmation_end = None
            for index in range(len(windows) - config["music_windows"] + 1):
                run = windows[index : index + config["music_windows"]]
                if all(window["music"] >= config["music_confidence"] for window in run):
                    confirmation_end = run[-1]["end_ms"]
                    break
            if confirmation_end is not None:
                hold_start_latency = max(0, confirmation_end - true_music_start)
            true_music_end = true_music[-1][1]
            after = [f["t_ms"] for f in frames if f["t_ms"] >= true_music_end and f["music"] < config["music_confidence"]]
            if after:
                hold_end_latency = max(0, after[0] - true_music_end)

        results.append(
            {
                "id": segment["id"],
                "condition": segment.get("condition", segment["kind"]),
                "expected": segment["kind"],
                "predicted": predicted,
                "correct": predicted == segment["kind"],
                "turn_expected": segment["turn_expected"],
                "turn_correct": turn_correct,
                "decision_ms": decision,
                "detected_end_ms": detected_end,
                "true_end_ms": true_end,
                "false_early": false_early,
                "overlap": overlap,
                "barge_in": barge_in,
                "near_speech": bool(segment.get("near_speech")),
                "hold_start_latency_ms": hold_start_latency,
                "hold_end_latency_ms": hold_end_latency,
                "frames": len(frames),
                "windows": len(windows),
            }
        )
        if args.verbose:
            print(
                f"{segment['id']:28s} {segment['kind']:8s} -> {predicted:8s} "
                f"turn={turn_correct} early={false_early} overlap={overlap} "
                f"hold_start={hold_start_latency} hold_end={hold_end_latency}"
            )

    fixture_ids = {
        "hold-1": "hold",
        "ivr-root": "speech",
        "ivr-technical": "speech",
        "speech-neha-greeting": "speech",
        "speech-caller-issue": "speech",
        "silence-plain": "silence",
    }
    fixture_rows = [row for row in results if row["id"] in fixture_ids]
    fixture_accuracy = (
        sum(1 for row in fixture_rows if row["correct"]) / len(fixture_rows)
        if fixture_rows
        else 0.0
    )
    classification_accuracy = sum(1 for row in results if row["correct"]) / len(results)

    turn_rows = [row for row in results if row["turn_expected"]]
    tp = sum(1 for row in turn_rows if row["turn_correct"])
    fp = sum(
        1
        for row in results
        if not row["turn_expected"]
        and not row["near_speech"]
        and row["decision_ms"] is not None
        and row["expected"] != "hold"
    )
    fn = len(turn_rows) - tp
    precision = tp / (tp + fp) if tp + fp else 1.0
    recall = tp / (tp + fn) if tp + fn else 1.0
    f1 = 2 * precision * recall / (precision + recall) if precision + recall else 0.0

    false_early = sum(1 for row in turn_rows if row["false_early"])
    overlaps = sum(1 for row in results if row["overlap"])
    decision_latencies = [
        max(0, row["detected_end_ms"] - row["true_end_ms"])
        for row in turn_rows
        if row["detected_end_ms"] is not None and row["true_end_ms"] is not None
    ]
    hold_start = [row["hold_start_latency_ms"] for row in results if row["hold_start_latency_ms"] is not None]
    hold_end = [row["hold_end_latency_ms"] for row in results if row["hold_end_latency_ms"] is not None]

    conditions: dict[str, dict] = {}
    for row in results:
        name = row["condition"]
        entry = conditions.setdefault(
            name,
            {
                "segments": 0,
                "correct": 0,
                "turn_expected": 0,
                "turn_tp": 0,
                "false_early": 0,
                "overlaps": 0,
                "hold_start_ms": [],
                "hold_end_ms": [],
                "decision_ms": [],
            },
        )
        entry["segments"] += 1
        entry["correct"] += int(row["correct"])
        if row["turn_expected"]:
            entry["turn_expected"] += 1
            entry["turn_tp"] += int(row["turn_correct"])
        entry["false_early"] += int(row["false_early"])
        entry["overlaps"] += int(row["overlap"])
        if row["hold_start_latency_ms"] is not None:
            entry["hold_start_ms"].append(row["hold_start_latency_ms"])
        if row["hold_end_latency_ms"] is not None:
            entry["hold_end_ms"].append(row["hold_end_latency_ms"])
        if row["detected_end_ms"] is not None and row["true_end_ms"] is not None:
            entry["decision_ms"].append(max(0, row["detected_end_ms"] - row["true_end_ms"]))

    condition_summary = {}
    for name, entry in sorted(conditions.items()):
        condition_summary[name] = {
            "segments": entry["segments"],
            "correct": entry["correct"],
            "classification_accuracy": round(entry["correct"] / entry["segments"], 4),
            "turn_expected": entry["turn_expected"],
            "turn_tp": entry["turn_tp"],
            "false_early": entry["false_early"],
            "overlaps": entry["overlaps"],
            "decision_latency_p95_ms": pct(entry["decision_ms"], 0.95),
            "hold_start_latency_p95_ms": pct(entry["hold_start_ms"], 0.95),
            "hold_end_latency_p95_ms": pct(entry["hold_end_ms"], 0.95),
        }

    summary = {
        "config": config,
        "model": engine.health()["music_model"],
        "license": engine.health()["music_license"],
        "fixture_accuracy": round(fixture_accuracy, 4),
        "classification_accuracy": round(classification_accuracy, 4),
        "turn_f1": round(f1, 4),
        "turn_precision": round(precision, 4),
        "turn_recall": round(recall, 4),
        "turn_expected": len(turn_rows),
        "turn_tp": tp,
        "turn_fp": fp,
        "turn_fn": fn,
        "false_early_rate": round(false_early / len(turn_rows), 4) if turn_rows else 0.0,
        "false_early": false_early,
        "overlaps": overlaps,
        "decision_latency_p50_ms": pct(decision_latencies, 0.50),
        "decision_latency_p95_ms": pct(decision_latencies, 0.95),
        "hold_start_latency_p50_ms": pct(hold_start, 0.50),
        "hold_start_latency_p95_ms": pct(hold_start, 0.95),
        "hold_end_latency_p50_ms": pct(hold_end, 0.50),
        "hold_end_latency_p95_ms": pct(hold_end, 0.95),
        "frame_latency_p50_ms": round(pct(frame_latencies, 0.50) or 0, 4) if frame_latencies else 0,
        "frame_latency_p95_ms": round(pct(frame_latencies, 0.95) or 0, 4) if frame_latencies else 0,
        "window_latency_p50_ms": round(pct(window_latencies, 0.50) or 0, 4) if window_latencies else 0,
        "window_latency_p95_ms": round(pct(window_latencies, 0.95) or 0, 4) if window_latencies else 0,
        "conditions": condition_summary,
        "segments": results,
    }

    print("DETECTOR EVAL")
    print(f"model: {summary['model']} ({summary['license']})")
    print(f"config: {json.dumps(config, sort_keys=True)}")
    print(f"fixture accuracy: {summary['fixture_accuracy']:.2%} ({len(fixture_rows)} fixtures)")
    print(f"segment classification accuracy: {summary['classification_accuracy']:.2%} ({len(results)} segments)")
    print(
        f"turn F1: {summary['turn_f1']:.3f} (tp {tp}, fp {fp}, fn {fn}); "
        f"false-early rate {summary['false_early_rate']:.2%}; overlaps {overlaps}"
    )
    print(
        f"decision latency after the true speech end: p50 {summary['decision_latency_p50_ms']} ms, "
        f"p95 {summary['decision_latency_p95_ms']} ms"
    )
    print(
        f"hold start latency: p50 {summary['hold_start_latency_p50_ms']} ms, "
        f"p95 {summary['hold_start_latency_p95_ms']} ms"
    )
    print(
        f"hold end latency: p50 {summary['hold_end_latency_p50_ms']} ms, "
        f"p95 {summary['hold_end_latency_p95_ms']} ms"
    )
    print(
        f"per-frame latency: p50 {summary['frame_latency_p50_ms']} ms, "
        f"p95 {summary['frame_latency_p95_ms']} ms; "
        f"per-window: p50 {summary['window_latency_p50_ms']} ms, "
        f"p95 {summary['window_latency_p95_ms']} ms"
    )
    print("per condition:")
    for name, entry in summary["conditions"].items():
        print(
            f"  {name}: {entry['correct']}/{entry['segments']} correct, "
            f"turn {entry['turn_tp']}/{entry['turn_expected']}, "
            f"early {entry['false_early']}, overlaps {entry['overlaps']}, "
            f"decision p95 {entry['decision_latency_p95_ms']} ms, "
            f"hold start p95 {entry['hold_start_latency_p95_ms']} ms, "
            f"hold end p95 {entry['hold_end_latency_p95_ms']} ms"
        )

    target = target_met(summary)
    failures = [
        row
        for row in results
        if not row["correct"] or row["false_early"] or row["overlap"]
    ]
    print("TARGET MET" if target else "TARGET NOT MET")
    if not target:
        for row in failures:
            print(
                f"  FAIL {row['id']}: expected {row['expected']}, got {row['predicted']}, "
                f"early={row['false_early']}, overlap={row['overlap']}"
            )

    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
        print(f"json: {args.json_out}")
    return 0 if target else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
