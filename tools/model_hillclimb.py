#!/usr/bin/env python3
"""Run one demo call against a candidate GGUF and score coherence + latency.

The metric is `gen_ms_sum`: the sum of `latency_ms` over the agent speech
events whose source is llama.cpp. The gate is the canonical broadband flow, the
exact complaint and credit outcomes, and zero scripted/guard fallbacks from
Neha, Priya, or the caller. The request-driven gate for the other scenarios is
`cargo test -p seedha-e2e --test two_agent_e2e` with `E2E_SCENARIO`; this script
keeps the broadband beat scorer.

Examples:
  python tools/model_hillclimb.py score --state .audit/model-hillclimb/runs/x.json
  python tools/model_hillclimb.py run --candidate qwen2.5-3b-instruct-q4_k_m
  python tools/model_hillclimb.py run --candidate qwen3-1.7b-q4_k_m --temperature 0.2 --max-tokens 128
  python tools/model_hillclimb.py run --candidate qwen3-1.7b-q4_k_m --prompt "cancel my wifi"
  python tools/model_hillclimb.py report
  python tools/model_hillclimb.py selftest

The run mode drives the root docker compose project. Set DOCKER_HOST when the
engine is not the default. It leaves the stack up after the call. The candidate
is hardlinked to models/model.gguf, so model-init skips its download.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import re
import shutil
import statistics
import subprocess
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
AUDIT = ROOT / ".audit" / "model-hillclimb"
RUNS = AUDIT / "runs"
CANDIDATES = ROOT / "models" / "candidates"
ACTIVE = ROOT / "models" / "model.gguf"
OVERRIDE = AUDIT / "compose-override.yml"
TOKEN = "dev-observer-token"
BASE_URL = "http://127.0.0.1:8080"
DEFAULT_HOLD_SCALE = 0.05
MODEL_ALIAS = "qwen3-4b"
BASE_LLM_COMMAND = [
    "-m",
    "/models/model.gguf",
    "--host",
    "0.0.0.0",
    "--port",
    "11435",
    "-c",
    "4096",
    "-np",
    "1",
    "--alias",
    MODEL_ALIAS,
    "--jinja",
]
EXPECTED = [
    "neha_greet",
    "issue",
    "transfer1",
    "priya_greet",
    "mobile",
    "line_test",
    "visit_offer",
    "agree",
    "complaint",
    "credit_ask",
    "transfer2",
    "suresh",
    "credit",
    "agent_close",
    "suresh_close",
]
AGENT_SPEAKERS = {"agent", "neha", "priya"}


def digits(text: str) -> str:
    return re.sub(r"\D", "", text or "")


def load_state(path: Path) -> dict:
    data = json.loads(path.read_text(encoding="utf-8"))
    if "events" in data:
        return data
    if "ui_events" in data:
        return {"events": data["ui_events"], "running": False}
    raise SystemExit(f"{path}: no events array")


def detect_beats(events: list[dict]) -> list[str]:
    """Append each canonical beat the first time its evidence appears."""
    seen: list[str] = []

    def add(name: str) -> None:
        if name not in seen:
            seen.append(name)

    for event in events:
        kind = event.get("kind")
        if kind == "transfer":
            if event.get("to") == "Priya":
                add("transfer1")
            elif event.get("to") == "Suresh":
                add("transfer2")
            continue
        if kind != "speech":
            continue
        speaker = event.get("speaker")
        text = (event.get("text") or "").lower()
        if speaker == "neha":
            if "neha" in text and any(
                token in text for token in ("ai", "assistant", "not a person")
            ):
                add("neha_greet")
        elif speaker == "priya":
            if "priya" in text and any(
                token in text for token in ("ai", "assistant", "not a person")
            ):
                add("priya_greet")
            if any(
                token in text
                for token in ("line test", "fault", "line cut", "ont", "signal")
            ):
                add("line_test")
            if (
                ("visit" in text or "engineer" in text)
                and (
                    "?" in text
                    or "yes or no" in text
                    or "tomorrow" in text
                    or "29" in text
                    or "10" in text
                    or "12" in text
                )
            ):
                add("visit_offer")
            if "airtel-4821" in text:
                add("complaint")
        elif speaker == "agent":
            if "broadband" in text and (
                "down" in text or "red light" in text or "outage" in text
            ):
                add("issue")
            if "9812345678" in digits(text):
                add("mobile")
            if "visit_offer" in seen and any(
                token in text
                for token in (
                    "yes",
                    "works",
                    "book",
                    "go ahead",
                    "sure",
                    "okay",
                )
            ):
                add("agree")
            if "credit" in text:
                add("credit_ask")
            if "credit" in seen and any(
                token in text for token in ("thank", "good day", "great day", "bye")
            ):
                add("agent_close")
        elif speaker == "suresh":
            if "suresh" in text and "billing" in text:
                add("suresh")
            if "cr-3day-4821" in text:
                add("credit")
            if "welcome" in text or "take care" in text:
                add("suresh_close")
    return seen


def score_state(state: dict) -> dict:
    events = state.get("events") or []
    speech = [e for e in events if e.get("kind") == "speech"]
    merged = []
    for event in speech:
        if merged:
            previous = merged[-1]
            previous_end = int(previous.get("at_ms") or 0) + int(previous.get("ms") or 0)
            gap = int(event.get("at_ms") or 0) - previous_end
            if (
                event.get("speaker") == previous.get("speaker")
                and event.get("source") == previous.get("source")
                and 0 <= gap < 1_500
            ):
                previous["text"] = (
                    f'{previous.get("text", "")} {event.get("text", "")}'.strip()
                )
                previous["ms"] = (
                    int(event.get("at_ms") or 0)
                    + int(event.get("ms") or 0)
                    - int(previous.get("at_ms") or 0)
                )
                previous["latency_ms"] = int(previous.get("latency_ms") or 0) + int(
                    event.get("latency_ms") or 0
                )
                continue
        merged.append(dict(event))
    speech = merged
    model_speech = [
        e for e in speech if str(e.get("source", "")).startswith("llama.cpp")
    ]
    fallbacks = [
        e
        for e in speech
        if e.get("speaker") in AGENT_SPEAKERS
        and e.get("source") in ("scripted", "guard")
    ]
    tools = [e for e in events if e.get("kind") == "tool"]
    signature = detect_beats(events)
    errors: list[str] = []

    latencies = sorted(int(e.get("latency_ms") or 0) for e in model_speech)
    gen_ms_sum = sum(latencies)
    gen_median = statistics.median(latencies) if latencies else 0
    gen_p95 = (
        latencies[max(0, math.ceil(0.95 * len(latencies)) - 1)] if latencies else 0
    )
    gen_max = latencies[-1] if latencies else 0

    ttfa = []
    for index, event in enumerate(speech):
        if not str(event.get("source", "")).startswith("llama.cpp") or index == 0:
            continue
        previous = speech[index - 1]
        if previous.get("speaker") not in ("agent", "neha", "priya", "suresh"):
            continue
        gap = int(event.get("at_ms") or 0) - (
            int(previous.get("at_ms") or 0) + int(previous.get("ms") or 0)
        )
        if 0 < gap < 10_000:
            ttfa.append(gap)
    ttfa_median = statistics.median(ttfa) if ttfa else 0
    ttfa_p90 = (
        sorted(ttfa)[max(0, math.ceil(0.9 * len(ttfa)) - 1)] if ttfa else 0
    )

    if signature != EXPECTED:
        missing = [beat for beat in EXPECTED if beat not in signature]
        extra = [beat for beat in signature if beat not in EXPECTED]
        if missing:
            errors.append(f"missing beats: {','.join(missing)}")
        if extra:
            errors.append(f"unexpected beats: {','.join(extra)}")
        if not missing and not extra:
            errors.append(f"beat order differs: {','.join(signature)}")

    outcome = next((e for e in events if e.get("kind") == "outcome"), None)
    ended = next((e for e in events if e.get("kind") == "ended"), None)
    if outcome is None:
        errors.append("no outcome event")
    else:
        if outcome.get("complaint_id") != "AIRTEL-4821":
            errors.append(f"complaint_id={outcome.get('complaint_id')!r}")
        if outcome.get("transfers") != 2:
            errors.append(f"transfers={outcome.get('transfers')!r}")
        if outcome.get("user_wait_s") != 120:
            errors.append(f"user_wait_s={outcome.get('user_wait_s')!r}")
        if outcome.get("promised") != "29 November 2026, 10:00-12:00":
            errors.append(f"promised={outcome.get('promised')!r}")
        if outcome.get("follow_up") != "30 Nov, 11 am":
            errors.append(f"follow_up={outcome.get('follow_up')!r}")
    if ended is None:
        errors.append("no ended event")
    elif ended.get("reason") != "completed":
        errors.append(f"end reason={ended.get('reason')!r}")

    if fallbacks:
        errors.append(f"fallback lines={len(fallbacks)}")

    tool_by_name = {}
    for index, tool in enumerate(tools):
        tool_by_name.setdefault(tool.get("name"), []).append((index, tool))
    for name in ("lookup_account", "run_line_test", "create_complaint", "book_visit", "issue_credit"):
        if name not in tool_by_name:
            errors.append(f"missing tool {name}")
    if "create_complaint" in tool_by_name:
        result = str(tool_by_name["create_complaint"][0][1].get("result", ""))
        if "AIRTEL-4821" not in result:
            errors.append(f"create_complaint result={result!r}")
    if "book_visit" in tool_by_name:
        result = str(tool_by_name["book_visit"][0][1].get("result", ""))
        if result.startswith("error") or "29 November 2026" not in result or "10:00-12:00" not in result:
            errors.append(f"book_visit result={result!r}")
    if "issue_credit" in tool_by_name:
        result = str(tool_by_name["issue_credit"][0][1].get("result", ""))
        if "CR-3DAY-4821" not in result or "approved" not in result.lower():
            errors.append(f"issue_credit result={result!r}")

    def first_index(name: str) -> int | None:
        entries = tool_by_name.get(name)
        return entries[0][0] if entries else None

    if (first_index("lookup_account") is not None and first_index("run_line_test") is not None
            and first_index("lookup_account") > first_index("run_line_test")):
        errors.append("run_line_test ran before lookup_account")
    if (first_index("create_complaint") is not None and first_index("book_visit") is not None
            and first_index("create_complaint") > first_index("book_visit")):
        errors.append("book_visit ran before create_complaint")

    complaint_index = next(
        (i for i, e in enumerate(speech) if "airtel-4821" in (e.get("text") or "").lower()),
        None,
    )
    credit_index = next(
        (i for i, e in enumerate(speech) if "cr-3day-4821" in (e.get("text") or "").lower()),
        None,
    )
    if complaint_index is not None:
        for event in speech[:complaint_index]:
            if "airtel-4821" in (event.get("text") or "").lower():
                errors.append("complaint ID spoken before the complaint line")
                break
    if credit_index is not None:
        for event in speech[:credit_index]:
            if "cr-3day-4821" in (event.get("text") or "").lower():
                errors.append("credit reference spoken before the credit line")
                break

    for event in model_speech:
        text = (event.get("text") or "").strip()
        if not text:
            errors.append(f"empty {event.get('speaker')} line")
        elif len(text) > 400:
            errors.append(f"overlong {event.get('speaker')} line ({len(text)} chars)")

    missing = [beat for beat in EXPECTED if beat not in signature]
    extra = [beat for beat in signature if beat not in EXPECTED]
    score = 100
    score -= 10 * len(missing)
    score -= 10 * len(extra)
    if outcome is None or any(
        str(outcome.get(key)) != value
        for key, value in (
            ("complaint_id", "AIRTEL-4821"),
            ("transfers", "2"),
            ("user_wait_s", "120"),
            ("promised", "29 November 2026, 10:00-12:00"),
            ("follow_up", "30 Nov, 11 am"),
        )
    ):
        score -= 20
    if ended is None or ended.get("reason") != "completed":
        score -= 20
    score -= 5 * len(fallbacks)
    score -= 10 * len([e for e in errors if "tool" in e])
    score = max(0, score)

    wall = int(ended.get("at_ms") or 0) if ended else 0
    if not wall and events:
        wall = max(int(e.get("at_ms") or 0) for e in events)

    return {
        "gate": not errors,
        "same": not errors,
        "score": score,
        "errors": errors,
        "signature": signature,
        "expected_signature": EXPECTED,
        "gen_ms_sum": gen_ms_sum,
        "gen_median_ms": gen_median,
        "gen_p95_ms": gen_p95,
        "gen_max_ms": gen_max,
        "ttfa_ms_median": ttfa_median,
        "ttfa_ms_p90": ttfa_p90,
        "ttfa_samples": len(ttfa),
        "model_turns": len(model_speech),
        "fallbacks": len(fallbacks),
        "wall_ms": wall,
        "outcome": outcome,
        "ended": ended,
        "tool_calls": [
            {
                "name": e.get("name"),
                "agent": e.get("agent"),
                "args": e.get("args"),
                "result": e.get("result"),
            }
            for e in tools
        ],
        "transcript": [
            {
                "speaker": e.get("speaker"),
                "text": e.get("text"),
                "source": e.get("source"),
                "latency_ms": e.get("latency_ms", 0),
                "ms": e.get("ms", 0),
                "at_ms": e.get("at_ms", 0),
                "url": e.get("url"),
                "far_end": e.get("far_end"),
            }
            for e in speech
        ],
    }


def print_score(run: dict) -> None:
    print(
        f"run={run.get('run_id', '?')} candidate={run.get('candidate', '?')} "
        f"gate={'PASS' if run['gate'] else 'FAIL'} score={run['score']} same={run['same']}"
    )
    print(
        f"gen_ms_sum={run['gen_ms_sum']} median={run['gen_median_ms']} "
        f"p95={run['gen_p95_ms']} max={run['gen_max_ms']} "
        f"ttfa_median={run.get('ttfa_ms_median', 0)} ttfa_p90={run.get('ttfa_ms_p90', 0)} "
        f"model_turns={run['model_turns']} fallbacks={run['fallbacks']} "
        f"wall={run['wall_ms']}ms"
    )
    if run.get("outcome"):
        print(
            "outcome="
            + json.dumps(run["outcome"], ensure_ascii=False, sort_keys=True)
        )
    if run["errors"]:
        print("errors=" + " | ".join(run["errors"]))
    verification = run.get("verification") or {}
    if verification:
        audio = verification.get("audio") or {}
        agents = verification.get("agents") or {}
        print(
            f"e2e audio={','.join(audio)} agents={','.join(agents)} "
            f"near={verification.get('near_speech')} far={verification.get('far_speech')} "
            f"states={len(verification.get('states', []))} holds={len(verification.get('holds', []))}"
        )
    print("beats=" + ",".join(run["signature"]))


def compose(args: list[str], env: dict | None = None, timeout: int = 600) -> str:
    merged = os.environ.copy()
    if env:
        merged.update({key: str(value) for key, value in env.items()})
    completed = subprocess.run(
        ["docker", "compose", *args],
        cwd=ROOT,
        env=merged,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
    )
    if completed.returncode != 0:
        raise RuntimeError(
            f"docker compose {' '.join(args)} failed ({completed.returncode})\n"
            f"{completed.stdout[-2000:]}\n{completed.stderr[-2000:]}"
        )
    return completed.stdout


def compose_down(env: dict | None = None) -> None:
    merged = os.environ.copy()
    if env:
        merged.update({key: str(value) for key, value in env.items()})
    subprocess.run(
        ["docker", "compose", "down", "--remove-orphans"],
        cwd=ROOT,
        env=merged,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=180,
    )


def get_json(url: str, timeout: float = 10.0, method: str = "GET", body: bytes | None = None):
    request = urllib.request.Request(url, data=body, method=method)
    if body is not None:
        request.add_header("content-type", "application/json")
    with urllib.request.urlopen(request, timeout=timeout) as response:
        payload = response.read()
        return json.loads(payload) if payload else {}


def wait_http(url: str, timeout: float) -> None:
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            get_json(url, timeout=3)
            return
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError):
            time.sleep(1)
    raise RuntimeError(f"timed out waiting for {url}")


def wait_agents(env: dict, timeout: float) -> None:
    deadline = time.time() + timeout
    while time.time() < deadline:
        caller = compose(["logs", "--no-color", "caller"], env, 60)
        care = compose(["logs", "--no-color", "care"], env, 60)
        if "joined the line" in caller and "joined the line" in care:
            return
        time.sleep(2)
    raise RuntimeError("agents did not join the line")


def verify_call(state: dict, run_id: str) -> dict:
    errors: list[str] = []
    events = state.get("events") or []
    speech = [e for e in events if e.get("kind") == "speech"]
    caller = next(
        (
            e
            for e in speech
            if e.get("speaker") == "agent"
            and str(e.get("source", "")).startswith("llama.cpp")
            and e.get("url")
        ),
        None,
    )
    care = next(
        (
            e
            for e in speech
            if e.get("speaker") in ("neha", "priya", "suresh")
            and str(e.get("source", "")).startswith("llama.cpp")
            and e.get("url")
        ),
        None,
    )
    audio = {}
    for label, event in (("caller", caller), ("care", care)):
        if event is None:
            errors.append(f"{label} has no model audio url")
            continue
        try:
            with urllib.request.urlopen(BASE_URL + event["url"], timeout=10) as response:
                data = response.read()
                status = response.status
            wav = status == 200 and data[:4] == b"RIFF"
            audio[label] = {"url": event["url"], "bytes": len(data), "wav": wav}
            if not wav:
                errors.append(f"{label} audio is not a wav")
        except Exception as error:
            errors.append(f"{label} audio fetch failed: {error}")

    agents = {}
    for role, port, token in (
        ("caller", 8091, "caller-debug-token"),
        ("care", 8092, "care-debug-token"),
    ):
        try:
            output = compose(
                [
                    "exec",
                    "-T",
                    role,
                    "curl",
                    "-sS",
                    "-H",
                    f"x-debug-token: {token}",
                    f"http://127.0.0.1:{port}/debug/state",
                ],
                {},
                30,
            )
            data = json.loads(output)
            agents[role] = {
                "turns": data.get("turns"),
                "last_text": data.get("last_text"),
                "model": data.get("model"),
            }
            if int(data.get("turns") or 0) <= 0:
                errors.append(f"{role} has no turns")
            if not str(data.get("last_text") or "").strip():
                errors.append(f"{role} has no last_text")
        except Exception as error:
            errors.append(f"{role} debug failed: {error}")

    evidence = {}
    evidence_path = None
    try:
        evidence = get_json(f"{BASE_URL}/api/evidence?token={TOKEN}", 10)
        RUNS.mkdir(parents=True, exist_ok=True)
        path = RUNS / f"{run_id}.evidence.json"
        path.write_text(json.dumps(evidence, ensure_ascii=False), encoding="utf-8")
        evidence_path = str(path)
    except Exception as error:
        errors.append(f"evidence fetch failed: {error}")

    near = [r for r in evidence.get("speech", []) if r.get("far_end") is False]
    far = [r for r in evidence.get("speech", []) if r.get("far_end") is True]
    if evidence and not near:
        errors.append("no near-end speech in evidence")
    if evidence and not far:
        errors.append("no far-end speech in evidence")
    ordered = sorted(evidence.get("speech", []), key=lambda r: int(r.get("start_ms") or 0))
    for first, second in zip(ordered, ordered[1:]):
        if int(second.get("start_ms") or 0) < int(first.get("end_ms") or 0):
            errors.append("overlapping speech in evidence")
            break
    holds = evidence.get("holds", [])
    declared = {int(h.get("declared_s") or 0) for h in holds}
    if evidence and not {30, 90}.issubset(declared):
        errors.append("missing declared 30/90 hold")
    if evidence and not any(int(h.get("hold_state_ms") or 0) > 0 for h in holds):
        errors.append("no hold state time")
    states = {str(s.get("state") or "") for s in evidence.get("states", [])}
    for needed in ("hold", "other_speaking", "your_turn", "speaking"):
        if evidence and needed not in states:
            errors.append(f"missing state {needed}")
    if evidence and (evidence.get("end") or {}).get("reason") != "completed":
        errors.append("evidence end is not completed")

    return {
        "errors": errors,
        "audio": audio,
        "agents": agents,
        "near_speech": len(near),
        "far_speech": len(far),
        "states": sorted(states),
        "holds": [
            {
                "declared_s": h.get("declared_s"),
                "hold_state_ms": h.get("hold_state_ms"),
                "music_windows": h.get("music_windows"),
            }
            for h in holds
        ],
        "evidence_path": evidence_path,
    }


def link_model(candidate: Path) -> None:
    if not candidate.exists():
        raise SystemExit(f"candidate not found: {candidate}")
    if candidate.stat().st_size < 100 * 1024 * 1024:
        raise SystemExit(f"candidate is too small: {candidate} ({candidate.stat().st_size} bytes)")
    if candidate.resolve() == ACTIVE.resolve():
        print(f"active model: {ACTIVE} ({ACTIVE.stat().st_size} bytes)")
        return
    part = ACTIVE.with_name("model.gguf.part")
    for path in (ACTIVE, part):
        try:
            path.unlink()
        except FileNotFoundError:
            pass
    try:
        os.link(candidate, ACTIVE)
    except OSError:
        shutil.copyfile(candidate, ACTIVE)
    print(f"active model: {candidate} -> {ACTIVE} ({ACTIVE.stat().st_size} bytes)")


def write_override(alias: str, server_args: list[str]) -> Path | None:
    if not server_args:
        try:
            OVERRIDE.unlink()
        except FileNotFoundError:
            pass
        return None
    command = [*BASE_LLM_COMMAND[:-2], alias, BASE_LLM_COMMAND[-1], *server_args]
    lines = ["services:", "  llm:", "    command:"]
    lines.extend(f"      - {json.dumps(item)}" for item in command)
    OVERRIDE.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return OVERRIDE


def run_call(args: argparse.Namespace) -> dict:
    candidate = Path(args.candidate)
    if not candidate.is_absolute():
        if not candidate.name.lower().endswith(".gguf"):
            candidate = candidate.with_name(candidate.name + ".gguf")
        candidate = CANDIDATES / candidate
    alias = args.alias or candidate.stem.replace("_", "-")
    env = {
        "DEMO_HOLD_SCALE": str(args.hold_scale),
        "LLAMA_MODEL": alias,
        "LLM_TEMPERATURE": str(args.temperature),
        "LLM_MAX_TOKENS": str(args.max_tokens),
    }
    for key, value in (
        ("LLM_TOP_P", args.top_p),
        ("LLM_TOP_K", args.top_k),
        ("LLM_MIN_P", args.min_p),
        ("LLM_REPEAT_PENALTY", args.repeat_penalty),
    ):
        if value is not None:
            env[key] = str(value)
    if args.barge:
        env["LINE_BARGE_IN"] = "1"

    override = write_override(alias, args.server_arg)
    compose_prefix = ["-f", "docker-compose.yml"]
    if args.gpu:
        compose_prefix.extend(["-f", "docker-compose.gpu.yml"])
    if override:
        compose_prefix.extend(["-f", override.relative_to(ROOT).as_posix()])

    run_id = args.run_id or (
        f"{candidate.stem}-t{args.temperature:g}-m{args.max_tokens}-"
        f"{datetime.now(timezone.utc).strftime('%Y%m%dT%H%M%SZ')}"
    )
    print(f"run={run_id} candidate={candidate.name} alias={alias} hold={args.hold_scale}")
    compose_down(env)
    link_model(candidate)
    up = [*compose_prefix, "up", "-d", "--no-build"]
    compose(up, env, 600)
    try:
        wait_http(f"{BASE_URL}/api/health", 180)
        wait_agents(env, 240)
        try:
            get_json(
                f"{BASE_URL}/api/demo/start?token={TOKEN}",
                10,
                "POST",
                json.dumps({"prompt": args.prompt}).encode(),
            )
        except urllib.error.HTTPError as error:
            if error.code != 409:
                raise
            get_json(f"{BASE_URL}/api/demo/reset?token={TOKEN}", 10, "POST")
            get_json(
                f"{BASE_URL}/api/demo/start?token={TOKEN}",
                10,
                "POST",
                json.dumps({"prompt": args.prompt}).encode(),
            )
        deadline = time.time() + args.timeout
        state = {"events": [], "running": True}
        while time.time() < deadline:
            state = get_json(f"{BASE_URL}/api/state?token={TOKEN}", 10)
            if not state.get("running"):
                break
            time.sleep(2)
        else:
            state["timed_out"] = True
        scored = score_state(state)
        verification = verify_call(state, run_id)
        scored["verification"] = verification
        if verification["errors"]:
            scored["errors"].extend(verification["errors"])
            scored["gate"] = False
            scored["same"] = False
            scored["score"] = max(0, scored["score"] - 5 * len(verification["errors"]))
        run = {
            "run_id": run_id,
            "candidate": candidate.name,
            "candidate_path": str(candidate),
            "alias": alias,
            "hold_scale": args.hold_scale,
            "temperature": args.temperature,
            "max_tokens": args.max_tokens,
            "top_p": args.top_p,
            "top_k": args.top_k,
            "min_p": args.min_p,
            "repeat_penalty": args.repeat_penalty,
            "server_args": args.server_arg,
            "finished_at": datetime.now(timezone.utc).isoformat(),
            **scored,
        }
        RUNS.mkdir(parents=True, exist_ok=True)
        path = RUNS / f"{run_id}.json"
        path.write_text(json.dumps(run, indent=2, ensure_ascii=False), encoding="utf-8")
        print_score(run)
        print(f"saved {path}")
        return run
    except Exception:
        raise


def command_score(args: argparse.Namespace) -> int:
    state = load_state(Path(args.state))
    run = score_state(state)
    run["run_id"] = Path(args.state).stem
    if args.json_out:
        Path(args.json_out).write_text(
            json.dumps(run, indent=2, ensure_ascii=False), encoding="utf-8"
        )
    print_score(run)
    return 0 if run["gate"] else 1


def fixture(good: bool = True) -> dict:
    def speech(speaker, text, at, source="llama.cpp:fixture", latency=1000):
        return {
            "kind": "speech",
            "speaker": speaker,
            "text": text,
            "source": source,
            "latency_ms": latency,
            "ms": latency,
            "at_ms": at,
        }

    def tool(name, at, result, agent="PRIYA"):
        return {"kind": "tool", "name": name, "agent": agent, "at_ms": at, "result": result, "args": ""}

    events = [
        {"kind": "started", "at_ms": 0},
        speech("neha", "Hi, I'm Neha from Airtel front office. I'm an AI assistant. How can I help?", 9000),
        speech("agent", "The customer's broadband has been down for three days and the router shows a red light.", 11000),
        speech("neha", "Please hold. I'll connect you to broadband technical.", 13000),
        {"kind": "transfer", "from": "Neha", "to": "Priya", "wait_s": 30, "at_ms": 14000},
        speech("priya", "I'm Priya from Airtel broadband technical. I'm an AI assistant. Can I have the registered mobile?", 20000),
        speech("agent", "98123 45678", 22000),
        tool("lookup_account", 23000, "Ravi Kumar, active"),
        tool("run_line_test", 23500, "fault, line cut or ONT fault"),
        speech("priya", "The line test shows a fault. Does tomorrow between 10 and 12 work for an engineer visit?", 25000),
        speech("agent", "Yes, please book it.", 27000),
        tool("create_complaint", 28000, "AIRTEL-4821, open"),
        tool("book_visit", 29000, "29 November 2026, 10:00-12:00"),
        speech("priya", "The complaint ID is AIRTEL-4821. The visit is tomorrow 10 to 12.", 30000),
        speech("agent", "Thank you. Please issue the three-day credit.", 32000),
        {"kind": "transfer", "from": "Priya", "to": "Suresh", "wait_s": 90, "at_ms": 34000},
        speech("suresh", "Hi, this is Suresh from billing and retention.", 40000),
        tool("issue_credit", 41000, "CR-3DAY-4821, approved", agent="SURESH"),
        speech("suresh", "The three-day credit is approved, reference CR-3DAY-4821.", 42000),
        speech("agent", "Thank you. Everything is confirmed. Have a good day.", 45000),
        speech("suresh", "You're welcome. Take care.", 46000),
        {
            "kind": "outcome",
            "complaint_id": "AIRTEL-4821",
            "promised": "29 November 2026, 10:00-12:00",
            "follow_up": "30 Nov, 11 am",
            "user_wait_s": 120,
            "transfers": 2,
            "at_ms": 47000,
        },
        {"kind": "ended", "reason": "completed", "text": "Everything's confirmed.", "at_ms": 48000},
    ]
    if not good:
        events = [e for e in events if not (e.get("kind") == "speech" and e.get("speaker") == "suresh" and "CR-3DAY-4821" in (e.get("text") or ""))]
        outcome = next(e for e in events if e.get("kind") == "outcome")
        outcome["complaint_id"] = "HUMAN HANDOFF"
    return {"events": events, "running": False}


def command_selftest() -> int:
    good = score_state(fixture(True))
    bad = score_state(fixture(False))
    print_score({**good, "run_id": "selftest-good", "candidate": "fixture"})
    print_score({**bad, "run_id": "selftest-bad", "candidate": "fixture"})
    ok = good["gate"] and not bad["gate"] and any("missing beats" in e for e in bad["errors"])
    print(f"selftest={'PASS' if ok else 'FAIL'} good={good['gate']} bad={bad['gate']}")
    return 0 if ok else 1


def command_report(args: argparse.Namespace) -> int:
    runs = []
    for path in sorted(RUNS.glob("*.json")):
        try:
            runs.append(json.loads(path.read_text(encoding="utf-8")))
        except json.JSONDecodeError:
            continue
    runs.sort(key=lambda run: (not run.get("gate"), run.get("gen_ms_sum", 0)))
    print(f"{'run':48} {'gate':5} {'gen_ms':8} {'med':6} {'wall':8} {'fall':4}")
    for run in runs:
        print(
            f"{run.get('run_id','?'):48} "
            f"{'PASS' if run.get('gate') else 'FAIL':5} "
            f"{run.get('gen_ms_sum',0):8} "
            f"{run.get('gen_median_ms',0):6} "
            f"{run.get('wall_ms',0):8} "
            f"{run.get('fallbacks',0):4}"
        )
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    score = sub.add_parser("score", help="score an existing /api/state JSON")
    score.add_argument("--state", required=True)
    score.add_argument("--json-out")
    score.set_defaults(func=command_score)

    run = sub.add_parser("run", help="run one call and score it")
    run.add_argument("--candidate", required=True)
    run.add_argument("--alias")
    run.add_argument("--run-id")
    run.add_argument("--hold-scale", type=float, default=DEFAULT_HOLD_SCALE)
    run.add_argument("--prompt", default="", help="customer request; empty uses the broadband default")
    run.add_argument("--temperature", type=float, default=0.2)
    run.add_argument("--max-tokens", type=int, default=128)
    run.add_argument("--top-p", type=float)
    run.add_argument("--top-k", type=int)
    run.add_argument("--min-p", type=float)
    run.add_argument("--repeat-penalty", type=float)
    run.add_argument("--barge", action="store_true")
    run.add_argument("--gpu", action="store_true")
    run.add_argument("--server-arg", action="append", default=[])
    run.add_argument("--timeout", type=int, default=600)
    run.set_defaults(func=lambda ns: 0 if run_call(ns)["gate"] else 2)

    report = sub.add_parser("report", help="table of saved runs")
    report.set_defaults(func=command_report)

    selftest = sub.add_parser("selftest", help="prove the scorer separates good from bad")
    selftest.set_defaults(func=lambda _ns: command_selftest())

    args = parser.parse_args()
    if args.command == "run":
        return args.func(args)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
