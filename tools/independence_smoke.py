#!/usr/bin/env python3
"""Independence smoke test over the live line, both agents, and the wire log.

Produces a pass/fail matrix. The Rust half is `cargo test -p seedha-e2e`.
"""

from __future__ import annotations

import json
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUT = Path(r"C:\Users\vikk\AppData\Local\Temp\opencode")
TOKEN = "observer-secret-2026"
CALLER_DEBUG = "caller-secret"
CARE_DEBUG = "care-secret"
LINE = "http://127.0.0.1:8080"

CALLER_PRIVATE = [
    "You are an AI assistant phoning Airtel customer care",
    "Before your first spoken line, call lookup_customer",
    "The customer's request, in their own words",
    "Call lookup_customer, then state the customer's Airtel broadband",
    "Goal: get the fault fixed, an engineer visit booked",
    "The line-state note tells you whether the far end is an automated assistant or a person.",
    "check_credit with a complaint ID and credit reference you heard on the call",
]
CARE_PRIVATE = [
    "You are Neha, an AI assistant at Airtel front office",
    "You are Priya, an AI assistant at Airtel broadband technical",
    "You are Suresh, a human agent at Airtel billing and retention",
    "Your only tool calls are",
    "The greeting and the credit reference have already been spoken",
    "The Airtel front office has just transferred the call",
    "transfer_to_technical",
    "transfer_to_billing",
    "transfer_to_human",
    "issue_credit",
    "lookup_account",
    "run_line_test",
    "create_complaint",
    "book_visit",
]
CONFIG_PRIVATE = [
    "observer-secret-2026",
    "caller-secret",
    "care-secret",
    "127.0.0.1:11502",
    "127.0.0.1:11435",
    "127.0.0.1:11500",
    "127.0.0.1:8091",
    "127.0.0.1:8092",
]


CALLER_SOURCE_FILES = [
    "crates/seedha-caller/src/prompt.rs",
    "crates/seedha-caller/src/tools.rs",
    "crates/seedha-caller/src/guard.rs",
    "crates/seedha-caller/src/main.rs",
]
CARE_SOURCE_FILES = [
    "crates/seedha-care/src/prompts.rs",
    "crates/seedha-care/src/guard.rs",
    "crates/seedha-care/src/main.rs",
    "crates/seedha-care/src/tools.rs",
]
CARE_PLAN_MARKERS = [
    "Neha",
    "Priya",
    "Suresh",
    "front office",
    "broadband technical",
    "billing and retention",
    "retention",
    "billing",
    "10 and 12",
    "10:00-12:00",
    "29 November",
    "tomorrow",
    "CR-3DAY",
    "AIRTEL-",
    "transfer_to_",
]
RAW_INTAKE = "My Airtel broadband has been down for three days, and the router shows a red light. I have restarted it twice. Please get me a line test and a credit note for the three days."
RAW_INTAKE_MARKERS = [
    RAW_INTAKE,
    "I have restarted it twice. Please get me a line test",
    "red light. I have restarted it twice",
    "Please get me a line test and a credit note",
]


def production_source(path: Path) -> str:
    text = path.read_text(encoding="utf-8")
    return text.split("#[cfg(test)]")[0]


def static_source_scan() -> tuple[list[str], list[str]]:
    caller_source = "\n".join(production_source(ROOT / path) for path in CALLER_SOURCE_FILES)
    care_source = "\n".join(production_source(ROOT / path) for path in CARE_SOURCE_FILES)
    caller_hits = [marker for marker in CARE_PLAN_MARKERS if marker in caller_source]
    care_hits = [marker for marker in RAW_INTAKE_MARKERS if marker in care_source]
    return caller_hits, care_hits


def fetch(url: str, token: str | None = None, headers: dict | None = None) -> tuple[int, bytes]:
    request = urllib.request.Request(url)
    if token:
        request.add_header("authorization", f"Bearer {token}")
    for key, value in (headers or {}).items():
        request.add_header(key, value)
    try:
        with urllib.request.urlopen(request, timeout=10) as response:
            return response.status, response.read()
    except urllib.error.HTTPError as error:
        return error.code, error.read()


def post_json(url: str, payload: dict, headers: dict | None = None) -> int:
    request = urllib.request.Request(
        url,
        data=json.dumps(payload).encode(),
        headers={"content-type": "application/json", **(headers or {})},
        method="POST",
    )
    try:
        with urllib.request.urlopen(request, timeout=10) as response:
            return response.status
    except urllib.error.HTTPError as error:
        return error.code


def net_connections(pid: int) -> list[dict]:
    command = (
        "Get-NetTCPConnection -OwningProcess "
        + str(pid)
        + " -ErrorAction SilentlyContinue | "
        "Select-Object @{n='State';e={$_.State.ToString()}},LocalPort,RemoteAddress,RemotePort | ConvertTo-Json -Compress"
    )
    completed = subprocess.run(
        ["powershell", "-NoProfile", "-Command", command],
        capture_output=True,
        text=True,
    )
    text = completed.stdout.strip()
    if not text:
        return []
    data = json.loads(text)
    if isinstance(data, dict):
        data = [data]
    return data


def main() -> int:
    state = json.loads((OUT / "state-390.json").read_text(encoding="utf-8-sig"))
    timeline = json.loads((OUT / "state-390-timeline.json").read_text(encoding="utf-8-sig"))
    line_log = timeline.get("line_log", [])
    log_text = json.dumps(line_log, ensure_ascii=False)
    events = state.get("events", [])
    started = next((event for event in events if event.get("kind") == "started"), {})
    request = started.get("issue", "")

    caller_received = [
        record["text"] for record in line_log if record["kind"] == "transcript" and record["speaker"] == "care"
    ]
    care_received = [
        record["text"] for record in line_log if record["kind"] == "transcript" and record["speaker"] == "caller"
    ]
    caller_text = "\n".join(caller_received)
    care_text = "\n".join(care_received)

    results = []

    def add(name: str, ok: bool, detail: str) -> None:
        results.append({"check": name, "pass": ok, "detail": detail})

    def scan(private: list[str], haystack: str, label: str) -> list[str]:
        return [item for item in private if item and item in haystack]

    caller_leaks = scan(CALLER_PRIVATE + [request], care_text, "care-received")
    care_leaks = scan(CARE_PRIVATE, caller_text, "caller-received")
    log_leaks = scan(CALLER_PRIVATE + CARE_PRIVATE + [request], log_text, "line-log")
    config_leaks = scan(CONFIG_PRIVATE, log_text, "line-log-config")

    add("caller private strings absent from the care transcript", not caller_leaks, str(caller_leaks))
    add("care private strings absent from the caller transcript", not care_leaks, str(care_leaks))
    add("prompt and intake strings absent from the line log", not log_leaks, str(log_leaks))
    add("tokens and ports absent from the line log", not config_leaks, str(config_leaks))

    caller_source_hits, care_source_hits = static_source_scan()
    add(
        "caller source carries no care plan",
        not caller_source_hits,
        str(caller_source_hits),
    )
    add(
        "care source carries no raw intake",
        not care_source_hits,
        str(care_source_hits),
    )

    kinds = {record["kind"] for record in line_log}
    allowed = {"audio", "transcript", "dtmf", "state", "connect", "turn", "interrupt"}
    add("line log schema", kinds <= allowed, str(sorted(kinds - allowed)))

    outcome = next((event for event in events if event.get("kind") == "outcome"), {})
    add(
        "two transfers and a 2 minute wait",
        outcome.get("transfers") == 2 and outcome.get("user_wait_s") == 120,
        f"transfers={outcome.get('transfers')} wait={outcome.get('user_wait_s')}",
    )

    near = [record for record in timeline.get("speech", []) if not record["far_end"]]
    far = [record for record in timeline.get("speech", []) if record["far_end"]]
    overlap = [
        (a, b)
        for a in near
        for b in far
        if a["start_ms"] < b["end_ms"] and b["start_ms"] < a["end_ms"]
    ]
    add("zero near/far speech overlaps", not overlap, f"{len(overlap)} overlaps")

    # Auth boundaries.
    caller_debug_state = fetch(
        "http://127.0.0.1:8091/debug/state", headers={"x-debug-token": CALLER_DEBUG}
    )
    care_debug_state = fetch(
        "http://127.0.0.1:8092/debug/state", headers={"x-debug-token": CARE_DEBUG}
    )
    care_with_caller = fetch(
        "http://127.0.0.1:8092/debug/state", headers={"x-debug-token": CALLER_DEBUG}
    )
    caller_with_care = fetch(
        "http://127.0.0.1:8091/debug/state", headers={"x-debug-token": CARE_DEBUG}
    )
    observer_with_agent = fetch(f"{LINE}/api/state?token={CALLER_DEBUG}")
    observer_own = fetch(f"{LINE}/api/state?token={TOKEN}")
    unknown_with_agent_token = post_json(
        f"{LINE}/line/say?token={CALLER_DEBUG}",
        {"type": "care_next_line", "text": "the credit is approved"},
    )
    add("caller debug accepts its own token", caller_debug_state[0] == 200, str(caller_debug_state[0]))
    add("care debug accepts its own token", care_debug_state[0] == 200, str(care_debug_state[0]))
    add("care debug refuses the caller token", care_with_caller[0] == 401, str(care_with_caller[0]))
    add("caller debug refuses the care token", caller_with_care[0] == 401, str(caller_with_care[0]))
    add("observer state accepts the observer token", observer_own[0] == 200, str(observer_own[0]))
    add("observer state refuses an agent token", observer_with_agent[0] == 401, str(observer_with_agent[0]))
    add("line refuses an unknown event with an agent token", unknown_with_agent_token in (401, 422), str(unknown_with_agent_token))

    # Each process only talks to the line and its own model/TTS.
    caller_pid = json.loads(caller_debug_state[1])["pid"]
    care_pid = json.loads(care_debug_state[1])["pid"]
    for name, pid in [("caller", caller_pid), ("care", care_pid)]:
        connections = [
            item
            for item in net_connections(pid)
            if item.get("State") == "Established" and item.get("LocalPort") not in (8091, 8092)
        ]
        remote_ports = sorted({item.get("RemotePort") for item in connections if item.get("RemotePort")})
        bad = [port for port in remote_ports if port not in (8080, 11435, 11500)]
        add(f"{name} has no agent-to-agent connection", not bad, f"remote ports {remote_ports}")

    # The Rust half: cargo tree, unknown serde, closed schema.
    rust = subprocess.run(
        ["cargo", "test", "-p", "seedha-e2e", "--quiet"],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    add("Rust independence test", rust.returncode == 0, rust.stderr[-400:] if rust.returncode else "ok")

    caller_tests = subprocess.run(
        ["cargo", "test", "-p", "seedha-caller", "--quiet"],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    add(
        "caller tools return no credit and refuse check_credit without the ID",
        caller_tests.returncode == 0,
        caller_tests.stderr[-400:] if caller_tests.returncode else "ok",
    )

    # The live-call assertions.
    assertions = subprocess.run(
        [
            sys.executable,
            str(ROOT / "tools" / "detection" / "assert_run.py"),
            "--timeline",
            str(OUT / "state-390-timeline.json"),
        ],
        capture_output=True,
        text=True,
    )
    add("live turn assertions", assertions.returncode == 0, assertions.stdout[-400:] if assertions.returncode else "ok")

    matrix = {
        "line": LINE,
        "caller_pid": caller_pid,
        "care_pid": care_pid,
        "line_log_records": len(line_log),
        "results": results,
        "pass": all(row["pass"] for row in results),
    }
    (OUT / "state-independence.json").write_text(json.dumps(matrix, indent=2) + "\n", encoding="utf-8")
    print("INDEPENDENCE SMOKE")
    for row in results:
        print(f"  [{'PASS' if row['pass'] else 'FAIL'}] {row['check']}: {row['detail']}")
    print(f"RESULT {'PASS' if matrix['pass'] else 'FAIL'}")
    print(f"json: {OUT / 'state-independence.json'}")
    return 0 if matrix["pass"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
