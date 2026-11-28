#!/usr/bin/env python3
"""Run the one-knob-at-a-time detection hill-climb on the frozen set."""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HERE = Path(__file__).resolve().parent
AUDIT = ROOT / ".audit" / "detection"
CONFIGS = AUDIT / "configs"

BASELINE = {
    "vad_threshold": 0.5,
    "min_speech_ms": 120,
    "min_silence_ms": 200,
    "music_confidence": 0.2,
    "music_windows": 2,
    "hop_ms": 480,
    "ai_gap_ms": 600,
    "human_gap_ms": 1000,
    "reprompt_ms": 6000,
    "close_ms": 12000,
}

ITERATIONS = [
    ("hop-360", "a 0.36 s music hop cuts the hold start", {"hop_ms": 360}),
    ("hop-240", "a 0.24 s music hop cuts it further", {"hop_ms": 240}),
    ("music-confidence-025", "a higher music threshold filters speech bleed", {"music_confidence": 0.25}),
    ("music-confidence-015", "a lower music threshold catches a quiet bed", {"music_confidence": 0.15}),
    ("vad-055", "a higher VAD threshold trims the speech tail", {"vad_threshold": 0.55}),
    ("vad-045", "a lower VAD threshold catches quiet speech", {"vad_threshold": 0.45}),
    ("min-silence-150", "a shorter silence floor keeps a backchannel in the turn", {"min_silence_ms": 150}),
    ("min-silence-250", "a longer silence floor smooths a breath gap", {"min_silence_ms": 250}),
    ("gap-margin", "wider AI and human gaps add margin inside the allowed range", {"ai_gap_ms": 650, "human_gap_ms": 1050}),
    ("min-speech-100", "a shorter speech floor catches short words", {"min_speech_ms": 100}),
    ("music-windows-3", "three music windows suppress a false hold", {"music_windows": 3}),
]


def target_met(summary: dict) -> bool:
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


def score(summary: dict) -> float:
    if not target_met(summary):
        return -1_000_000 + 1000 * summary["fixture_accuracy"] + 100 * summary["turn_f1"]
    # The first four terms are the pass/fail gates; the rest breaks ties
    # toward lower latency and, last, a wider safe turn gap.
    return (
        1000 * summary["fixture_accuracy"]
        + 1000 * (1.0 - summary["false_early_rate"])
        + 1000.0 / (1.0 + summary["overlaps"])
        + 100 * summary["turn_f1"]
        - (summary["hold_start_latency_p95_ms"] or 0) / 100
        - (summary["hold_end_latency_p95_ms"] or 0) / 100
        - (summary["decision_latency_p95_ms"] or 0) / 100
        + (summary["config"]["ai_gap_ms"] - 550) / 10_000
        + (summary["config"]["human_gap_ms"] - 900) / 10_000
    )


def run(config: dict, name: str) -> dict:
    CONFIGS.mkdir(parents=True, exist_ok=True)
    config_path = CONFIGS / f"{name}.json"
    config_path.write_text(json.dumps(config, indent=2) + "\n", encoding="utf-8")
    out_path = CONFIGS / f"{name}.result.json"
    completed = subprocess.run(
        [
            sys.executable,
            str(HERE / "eval.py"),
            "--config",
            str(config_path),
            "--json-out",
            str(out_path),
        ],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    if not out_path.is_file():
        print(completed.stdout)
        print(completed.stderr, file=sys.stderr)
        raise SystemExit(f"eval failed for {name}")
    return json.loads(out_path.read_text(encoding="utf-8"))


def main() -> int:
    AUDIT.mkdir(parents=True, exist_ok=True)
    rows = [
        "id\thypothesis\tchange\tbefore\tafter\tdelta\tverdict\tnote\n"
    ]
    accepted = dict(BASELINE)
    baseline = run(accepted, "00-baseline")
    best_score = score(baseline)
    best = accepted
    print(
        f"00-baseline f1={baseline['turn_f1']} feat={baseline['fixture_accuracy']} "
        f"early={baseline['false_early_rate']} overlap={baseline['overlaps']} "
        f"hold_start={baseline['hold_start_latency_p95_ms']} "
        f"hold_end={baseline['hold_end_latency_p95_ms']} "
        f"decision={baseline['decision_latency_p95_ms']} score={best_score:.3f}"
    )
    rows.append(
        f"00-baseline\tfrozen baseline\t-\t-\tfeat {baseline['fixture_accuracy']:.2f} f1 {baseline['turn_f1']:.3f} hold_start {baseline['hold_start_latency_p95_ms']} ms\tscore {best_score:.3f}\tkept\tinitial config\n"
    )

    for index, (name, hypothesis, change) in enumerate(ITERATIONS, start=1):
        candidate = dict(best)
        candidate.update(change)
        summary = run(candidate, f"{index:02d}-{name}")
        candidate_score = score(summary)
        before_score = best_score
        kept = candidate_score > best_score
        verdict = "kept" if kept else "reverted"
        delta = candidate_score - before_score
        if kept:
            best = candidate
            best_score = candidate_score
        before = summary["config"]
        rows.append(
            f"{index:02d}-{name}\t{hypothesis}\t{json.dumps(change, sort_keys=True)}\t"
            f"score {before_score:.3f}\tfeat {summary['fixture_accuracy']:.2f} f1 {summary['turn_f1']:.3f} "
            f"early {summary['false_early_rate']:.2f} overlap {summary['overlaps']} "
            f"hold_start {summary['hold_start_latency_p95_ms']} ms hold_end {summary['hold_end_latency_p95_ms']} ms\t"
            f"score {candidate_score:.3f} delta {delta:+.3f}\t{verdict}\t"
            f"config {json.dumps(before, sort_keys=True)}\n"
        )
        print(
            f"{index:02d}-{name} f1={summary['turn_f1']} feat={summary['fixture_accuracy']} "
            f"early={summary['false_early_rate']} overlap={summary['overlaps']} "
            f"hold_start={summary['hold_start_latency_p95_ms']} "
            f"hold_end={summary['hold_end_latency_p95_ms']} "
            f"decision={summary['decision_latency_p95_ms']} "
            f"score={candidate_score:.3f} {verdict}"
        )

    (AUDIT / "decision.tsv").write_text("".join(rows), encoding="utf-8")
    (HERE / "config.json").write_text(json.dumps(best, indent=2) + "\n", encoding="utf-8")
    final = run(best, "99-final")
    (AUDIT / "final.json").write_text(json.dumps(final, indent=2) + "\n", encoding="utf-8")
    (AUDIT / "curve.json").write_text(
        json.dumps(
            {
                "baseline": baseline,
                "final": final,
                "accepted": best,
            },
            indent=2,
        )
        + "\n",
        encoding="utf-8",
    )
    print("final config:", json.dumps(best, sort_keys=True))
    print("final target:", "MET" if target_met(final) else "NOT MET")
    print("decision:", AUDIT / "decision.tsv")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
