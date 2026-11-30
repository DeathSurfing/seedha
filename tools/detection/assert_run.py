#!/usr/bin/env python3
"""Assert the detector-driven turn behaviour from a line timeline JSON."""

from __future__ import annotations

import argparse
import json
from pathlib import Path

LINE_LOG_KINDS = {"audio", "transcript", "dtmf", "state", "connect", "turn", "interrupt"}


def load(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8-sig"))


def overlaps(near: list[dict], far: list[dict]) -> list[dict]:
    found = []
    for a in near:
        for b in far:
            if a["start_ms"] < b["end_ms"] and b["start_ms"] < a["end_ms"]:
                found.append({"near": a["speaker"], "far": b["speaker"], "near_ms": [a["start_ms"], a["end_ms"]], "far_ms": [b["start_ms"], b["end_ms"]]})
    return found


def check_normal(e: dict) -> tuple[list[str], list[str]]:
    failures, notes = [], []
    holds = [h for h in e.get("holds", []) if h["declared_s"] in (30, 90)]
    notes.append(f"holds: {[(h['declared_s'], h['hold_state_ms'], h['confirmed_at_ms'] - h['source_start_ms']) for h in holds]}")
    for h in holds:
        target = 29_000 if h["declared_s"] == 30 else 89_000
        if h["hold_state_ms"] < target:
            failures.append(f"hold {h['declared_s']}s state interval {h['hold_state_ms']}ms is below {target}ms")
        state = [s for s in e.get("states", []) if s["state"] == "hold" and s["at_ms"] >= h["confirmed_at_ms"] and s["at_ms"] <= h["source_end_ms"] + 1_500]
        if state:
            start = state[0]["at_ms"]
            end = next((s["at_ms"] for s in e["states"] if s["at_ms"] > start and s["state"] != "hold"), None)
            if end is not None and end - start < target:
                failures.append(f"hold {h['declared_s']}s pill interval {end - start}ms is below {target}ms")
        start_latency = h["confirmed_at_ms"] - h["source_start_ms"]
        if start_latency >= 2_000:
            failures.append(f"hold {h['declared_s']}s start latency {start_latency}ms")
        after = [f["t_ms"] for f in e.get("frames", []) if f["t_ms"] >= h["source_end_ms"] and f["music"] < 0.2]
        if after:
            end_latency = after[0] - h["source_end_ms"]
            if end_latency >= 2_000:
                failures.append(f"hold {h['declared_s']}s end latency {end_latency}ms")

    speech = e.get("speech", [])
    near = [s for s in speech if not s["far_end"]]
    far = [s for s in speech if s["far_end"]]
    overlap = overlaps(near, far)
    if overlap:
        failures.append(f"{len(overlap)} near/far speech overlaps: {overlap}")
    notes.append(f"speech: {len(near)} near, {len(far)} far, overlaps {len(overlap)}")

    turns = e.get("turns", [])
    for h in holds:
        greeting = next((s for s in far if s["start_ms"] >= h["source_end_ms"]), None)
        if greeting is None:
            failures.append(f"no far-end greeting after the {h['declared_s']}s hold")
            continue
        turn = next((t for t in turns if t["role"] == "caller" and t["at_ms"] >= greeting["end_ms"]), None)
        if turn is None:
            failures.append(f"no caller turn after the {h['declared_s']}s hold greeting")
            continue
        ctx = turn["context"]
        first_near = next((s for s in near if s["start_ms"] >= ctx["far_end_speech_end_ms"]), None)
        if first_near is None:
            failures.append(f"no prober line after the {h['declared_s']}s hold")
            continue
        due = ctx["far_end_speech_end_ms"] + ctx["gap_ms"]
        if first_near["start_ms"] < due:
            failures.append(
                f"prober spoke {due - first_near['start_ms']}ms before the {h['declared_s']}s hold greeting end plus the {ctx['gap_ms']}ms gap"
            )
        notes.append(
            f"hold {h['declared_s']}: greeting_end {ctx['far_end_speech_end_ms']} gap {ctx['gap_ms']} prober_start {first_near['start_ms']} delta {first_near['start_ms'] - due}"
        )

    transfer_records = e.get("transfers", [])
    notes.append(f"transfers: {[(t['from'], t['to'], t['wait_s']) for t in transfer_records]}")
    if len(transfer_records) != 2:
        failures.append(f"expected 2 transfers, found {len(transfer_records)}")
    if e.get("end", {}).get("reason") != "completed":
        failures.append(f"end reason is {e.get('end', {}).get('reason')!r}, not completed")

    kinds = {record["kind"] for record in e.get("line_log", [])}
    unknown = kinds - LINE_LOG_KINDS
    if unknown:
        failures.append(f"line log has non-whitelisted kinds: {unknown}")
    notes.append(f"line log kinds: {sorted(kinds)}")
    return failures, notes


def check_control_a(e: dict) -> tuple[list[str], list[str]]:
    failures, notes = [], []
    near = [s for s in e.get("speech", []) if not s["far_end"]]
    far = [s for s in e.get("speech", []) if s["far_end"]]
    notes.append(f"prober lines {len(near)}, far-end lines {len(far)}, end {e.get('end', {}).get('reason')}")
    if near:
        failures.append(f"the prober spoke {len(near)} times after the suppressed greeting")
    if far:
        failures.append(f"the far end spoke {len(far)} times after the suppressed greeting")
    if not str(e.get("end", {}).get("reason", "")).startswith("no_answer"):
        failures.append("the call did not end with the no_answer timeout")
    if not any(s["state"] == "ended" for s in e.get("states", [])):
        failures.append("the state machine never reached ended")
    return failures, notes


def check_control_b(e: dict) -> tuple[list[str], list[str]]:
    failures, notes = [], []
    holds = e.get("holds", [])
    declared = [h["declared_s"] for h in holds]
    notes.append(f"holds {declared}, end {e.get('end', {}).get('reason')}")
    if 30 in declared or 90 in declared:
        failures.append("a transfer hold was reported from silence")
    if not str(e.get("end", {}).get("reason", "")).startswith("no_hold"):
        failures.append("the call did not end with the no_hold timeout")
    connects = [r for r in e.get("line_log", []) if r["kind"] == "connect"]
    roles = [r["role"] for r in connects]
    notes.append(f"connects {roles}")
    if any(role != "front-office" for role in roles):
        failures.append(f"the transfer advanced to {roles}")
    humans = [event["name"] for event in e.get("ui_events", []) if event.get("kind") == "human"]
    if any(name != "Neha" for name in humans):
        failures.append(f"a later care role connected: {humans}")
    return failures, notes


def check_control_c(e: dict) -> tuple[list[str], list[str]]:
    failures, notes = [], []
    interrupts = e.get("interrupts", [])
    near = [s for s in e.get("speech", []) if not s["far_end"]]
    notes.append(f"interrupts {len(interrupts)}, near {[(s['start_ms'], s['end_ms'], s['interrupted_ms']) for s in near]}")
    if not interrupts:
        failures.append("no barge-in interrupt was recorded")
    if not any(s["interrupted_ms"] > 0 for s in near):
        failures.append("the caller's line was not marked interrupted")
    if "barge_in" not in str(e.get("end", {}).get("reason", "")):
        failures.append("the call did not end on the barge-in")
    if not any(r["kind"] == "interrupt" for r in e.get("line_log", [])):
        failures.append("the line log has no interrupt record")
    return failures, notes


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--timeline", type=Path, required=True)
    parser.add_argument("--kind", choices=["normal", "a", "b", "c"], default="normal")
    parser.add_argument("--json-out", type=Path)
    args = parser.parse_args()

    evidence = load(args.timeline)
    checker = {
        "normal": check_normal,
        "a": check_control_a,
        "b": check_control_b,
        "c": check_control_c,
    }[args.kind]
    failures, notes = checker(evidence)
    print(f"ASSERT {args.kind}: {args.timeline}")
    for note in notes:
        print(f"  note: {note}")
    if failures:
        for failure in failures:
            print(f"  FAIL: {failure}")
        print("RESULT FAIL")
    else:
        print("RESULT PASS")
    if args.json_out:
        args.json_out.write_text(
            json.dumps({"kind": args.kind, "timeline": str(args.timeline), "pass": not failures, "failures": failures, "notes": notes}, indent=2)
            + "\n",
            encoding="utf-8",
        )
    return 0 if not failures else 1


if __name__ == "__main__":
    raise SystemExit(main())
