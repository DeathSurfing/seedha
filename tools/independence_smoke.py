#!/usr/bin/env python3
"""Independence smoke test over a live line capture.

The default target is the one-command Docker stack:

    docker compose up -d --build
    python tools/independence_smoke.py

It reads the line's current evidence from the privileged observer API. You can
also point it at a capture written by the live e2e:

    python tools/independence_smoke.py --evidence path/to/<call>.timeline.json

The old host-only debug ports (8091/8092) are not published by the Docker
stack. Set SEEDHA_AGENT_DEBUG=1 when the agents run on the host to include the
cross-token assertions.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUT = Path(r"C:\Users\vikk\AppData\Local\Temp\opencode")
DEFAULT_LINE = "http://127.0.0.1:8080"
DEFAULT_OBSERVER = "dev-observer-token"

CALLER_PRIVATE = [
    "You are an AI assistant phoning",
    "Before your first spoken line, call lookup_customer",
    "The customer's request, in their own words",
    "Goal: get the fault fixed",
    "check_reference never reveals a reference",
    "The line-state note tells you whether the far end is an automated assistant or a person.",
]
CARE_PRIVATE = [
    "You are {name}, an AI assistant at",
    "Known facts. You may only speak",
    "Your role's tools are",
    "The tool list offered in each turn is authoritative",
    "Never speak a reference before its tool has returned",
    "issue_credit",
    "lookup_account",
    "run_line_test",
    "run_speed_test",
    "check_network_status",
    "refresh_network_profile",
    "run_data_speed_test",
    "apply_data_fix",
    "create_complaint",
    "book_visit",
    "cancel_service",
    "create_order",
    "check_complaint",
    "check_order_status",
    "update_address",
    "request_port",
    "send_duplicate_bill",
    "reset_app_access",
    "open_case",
    "change_plan",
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


def fetch(url: str, headers: dict | None = None) -> tuple[int, bytes]:
    request = urllib.request.Request(url)
    for key, value in (headers or {}).items():
        request.add_header(key, value)
    try:
        with urllib.request.urlopen(request, timeout=10) as response:
            return response.status, response.read()
    except urllib.error.HTTPError as error:
        return error.code, error.read()
    except urllib.error.URLError as error:
        return 0, str(error).encode()


def get_json(url: str, headers: dict | None = None) -> tuple[int, dict]:
    status, body = fetch(url, headers)
    if status != 200:
        return status, {}
    return status, json.loads(body)


def load_evidence(path: Path | None, line: str, observer: str) -> tuple[int, dict]:
    if path is not None:
        return 200, json.loads(path.read_text(encoding="utf-8-sig"))
    return get_json(f"{line}/api/evidence?token={observer}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--evidence", type=Path, help="a line timeline JSON instead of the live stack")
    parser.add_argument("--line", default=os.environ.get("SEEDHA_LINE", DEFAULT_LINE))
    parser.add_argument("--observer", default=os.environ.get("SEEDHA_OBSERVER", DEFAULT_OBSERVER))
    parser.add_argument("--json-out", type=Path, default=OUT / "state-independence.json")
    args = parser.parse_args()

    status, evidence = load_evidence(args.evidence, args.line, args.observer)
    if status != 200 or not evidence:
        print("INDEPENDENCE SMOKE")
        print(
            f"  [FAIL] no current evidence at {args.line}/api/evidence (status {status}). "
            "Start `docker compose up -d --build`, make one call, then rerun; or pass --evidence <timeline.json>."
        )
        return 1

    ui_events = evidence.get("ui_events", [])
    started = next((event for event in ui_events if event.get("kind") == "started"), {})
    outcome = next((event for event in ui_events if event.get("kind") == "outcome"), {})
    line_log = evidence.get("line_log", [])
    log_text = json.dumps(line_log, ensure_ascii=False)
    request = started.get("issue", "")

    caller_received = [
        record["text"] for record in line_log if record["kind"] == "transcript" and record["speaker"] == "care"
    ]
    care_received = [
        record["text"] for record in line_log if record["kind"] == "transcript" and record["speaker"] == "caller"
    ]
    caller_text = "\n".join(caller_received)
    care_text = "\n".join(care_received)

    results: list[dict] = []

    def add(name: str, ok: bool, detail: str) -> None:
        results.append({"check": name, "pass": ok, "detail": detail})

    def skip(name: str, detail: str) -> None:
        results.append({"check": name, "pass": True, "skip": True, "detail": detail})

    def scan(private: list[str], haystack: str) -> list[str]:
        return [item for item in private if item and item in haystack]

    caller_leaks = scan(CALLER_PRIVATE + [request], care_text)
    care_leaks = scan(CARE_PRIVATE, caller_text)
    log_leaks = scan(CALLER_PRIVATE + CARE_PRIVATE + [request], log_text)
    config_leaks = scan(CONFIG_PRIVATE, log_text)

    add("caller private strings absent from the care transcript", not caller_leaks, str(caller_leaks))
    add("care private strings absent from the caller transcript", not care_leaks, str(care_leaks))
    add("prompt and intake strings absent from the line log", not log_leaks, str(log_leaks))
    add("tokens and ports absent from the line log", not config_leaks, str(config_leaks))

    caller_source_hits, care_source_hits = static_source_scan()
    add("caller source carries no care plan", not caller_source_hits, str(caller_source_hits))
    add("care source carries no raw intake", not care_source_hits, str(care_source_hits))

    kinds = {record["kind"] for record in line_log}
    allowed = {"audio", "transcript", "dtmf", "state", "connect", "turn", "interrupt"}
    add("line log schema", kinds <= allowed, str(sorted(kinds - allowed)))

    add("the plan came from the System 1 model", str(started.get("source", "")).startswith("system1:model:"), str(started.get("source", "")))
    add("the started event names the company", bool(started.get("company")), str(started.get("company", "")))
    departments = [record["department"] for record in line_log if record["kind"] == "connect"]
    company = started.get("company", "")
    add(
        "every connected department belongs to the plan's company",
        bool(departments) and all(department.startswith(company) for department in departments),
        str(departments),
    )

    transfers = evidence.get("transfers", [])
    transfer_events = [event for event in ui_events if event.get("kind") == "transfer"]
    wait_sum = sum(int(transfer.get("wait_s", 0)) for transfer in transfers)
    add(
        "the outcome counts the transfers and the wait its own records show",
        outcome.get("transfers") == len(transfers) and outcome.get("user_wait_s") == wait_sum,
        f"outcome transfers={outcome.get('transfers')} records={len(transfers)} wait={outcome.get('user_wait_s')} sum={wait_sum}",
    )
    add("the outcome has a labelled reference", bool(outcome.get("label")) and bool(outcome.get("reference")), f"{outcome.get('label')} / {outcome.get('reference')}")
    add("the outcome has a follow-up", bool(outcome.get("follow_up")), str(outcome.get("follow_up", "")))
    add("the result card events match the transfer records", len(transfer_events) == len(transfers), f"events={len(transfer_events)} records={len(transfers)}")

    speech_events = [event for event in ui_events if event.get("kind") == "speech"]
    bad_sources = [
        (event.get("source"), event.get("text"))
        for event in speech_events
        if event.get("source") in ("guard", "scripted")
    ]
    add("no guard or scripted agent speech", not bad_sources, str(bad_sources))
    model_lines = [
        event
        for event in speech_events
        if str(event.get("source", "")).startswith("llama.cpp:")
    ]
    add("every agent turn is model-generated", len(model_lines) >= 2, f"{len(model_lines)} model lines")

    plan = started.get("plan", "")
    checks = outcome.get("verified", [])
    if plan == "broadband_outage":
        add("the caller verified the complaint and the paired credit", "complaint" in checks and "credit" in checks, str(checks))
        add("the credit reference is in the outcome", bool(outcome.get("extra_reference")), str(outcome.get("extra_reference", "")))
    else:
        add("the caller verified the plan's reference", bool(checks), str(checks))

    near = [record for record in evidence.get("speech", []) if not record["far_end"]]
    far = [record for record in evidence.get("speech", []) if record["far_end"]]
    overlap = [
        (a, b)
        for a in near
        for b in far
        if a["start_ms"] < b["end_ms"] and b["start_ms"] < a["end_ms"]
    ]
    add("zero near/far speech overlaps", not overlap, f"{len(overlap)} overlaps")

    # The host-only debug endpoints. The Docker stack keeps them private.
    if os.environ.get("SEEDHA_AGENT_DEBUG") == "1":
        caller_status, _ = fetch("http://127.0.0.1:8091/debug/state", {"x-debug-token": "caller-secret"})
        care_status, _ = fetch("http://127.0.0.1:8092/debug/state", {"x-debug-token": "care-secret"})
        care_with_caller, _ = fetch("http://127.0.0.1:8092/debug/state", {"x-debug-token": "caller-secret"})
        caller_with_care, _ = fetch("http://127.0.0.1:8091/debug/state", {"x-debug-token": "care-secret"})
        add("caller debug accepts its own token", caller_status == 200, str(caller_status))
        add("care debug accepts its own token", care_status == 200, str(care_status))
        add("care debug refuses the caller token", care_with_caller == 401, str(care_with_caller))
        add("caller debug refuses the care token", caller_with_care == 401, str(caller_with_care))
    else:
        skip("agent debug token boundaries", "skipped: the Docker stack does not publish 8091/8092")

    observer_status, _ = get_json(f"{args.line}/api/state?token={args.observer}")
    agent_status, _ = get_json(f"{args.line}/api/state?token=caller-secret")
    add("observer state accepts the observer token", observer_status == 200, str(observer_status))
    add("observer state refuses an agent token", agent_status == 401, str(agent_status))

    # The Rust half runs in the normal workspace suite.
    rust = subprocess.run(
        ["cargo", "test", "-p", "seedha-e2e", "--quiet"],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    add("Rust independence tests", rust.returncode == 0, rust.stderr[-400:] if rust.returncode else "ok")

    if os.environ.get("SEEDHA_ASSERT_TURNS") == "1":
        capture = OUT / "state-independence-timeline.json"
        capture.write_text(json.dumps(evidence, indent=2) + "\n", encoding="utf-8")
        assertions = subprocess.run(
            [sys.executable, str(ROOT / "tools" / "detection" / "assert_run.py"), "--timeline", str(capture)],
            capture_output=True,
            text=True,
        )
        add("live turn assertions", assertions.returncode == 0, assertions.stdout[-400:] if assertions.returncode else "ok")
    else:
        skip("live turn assertions", "skipped: set SEEDHA_ASSERT_TURNS=1 for a real-hold broadband capture")

    matrix = {
        "line": args.line,
        "evidence": str(args.evidence) if args.evidence else "live",
        "plan": plan,
        "company": company,
        "line_log_records": len(line_log),
        "results": results,
        "pass": all(row["pass"] for row in results),
    }
    args.json_out.write_text(json.dumps(matrix, indent=2) + "\n", encoding="utf-8")
    print("INDEPENDENCE SMOKE")
    for row in results:
        state = "SKIP" if row.get("skip") else ("PASS" if row["pass"] else "FAIL")
        print(f"  [{state}] {row['check']}: {row['detail']}")
    print(f"RESULT {'PASS' if matrix['pass'] else 'FAIL'}")
    print(f"json: {args.json_out}")
    return 0 if matrix["pass"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
