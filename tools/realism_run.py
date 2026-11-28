#!/usr/bin/env python3
"""Run the demo dialogue N times and report the median realism score.

Start the line and the two agents with the text-only knobs first:

    $env:DEMO_NO_AUDIO = "1"
    $env:DEMO_HOLD_SCALE = "0"
    cargo run -p seedha-line
    cargo run -p seedha-caller
    cargo run -p seedha-care

Then:

    python tools/realism_run.py --runs 3 --token text-harness

The runner posts /api/demo/start, waits for the finished event, saves the full
/api/state JSON per run, and scores each transcript with realism_eval. Hold
audio and hold timing are not part of this text-only path.
"""

from __future__ import annotations

import argparse
import json
import os
import statistics
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import realism_eval  # noqa: E402


def request(url: str, method: str = "GET") -> bytes:
    req = urllib.request.Request(url, method=method)
    with urllib.request.urlopen(req, timeout=30) as response:
        return response.read()


def with_token(base: str, path: str, token: str) -> str:
    from urllib.parse import quote

    return f"{base.rstrip('/')}{path}?token={quote(token)}"


def fetch_state(base: str, token: str) -> dict:
    return json.loads(request(with_token(base, "/api/state", token)))


def finished(state: dict) -> bool:
    return any(event.get("kind") == "finished" for event in state.get("events", []))


def run_once(base: str, token: str, timeout_s: int) -> dict:
    try:
        request(with_token(base, "/api/demo/reset", token), method="POST")
    except urllib.error.HTTPError as error:
        if error.code != 409:
            raise
    body = json.dumps({"prompt": ""}).encode()
    req = urllib.request.Request(
        with_token(base, "/api/demo/start", token),
        data=body,
        headers={"content-type": "application/json"},
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=30) as response:
        if response.status not in (200, 202, 409):
            raise RuntimeError(f"start returned {response.status}")

    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        state = fetch_state(base, token)
        if finished(state):
            return state
        time.sleep(1.0)
    raise TimeoutError(f"the call did not finish within {timeout_s} s")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--url", default="http://127.0.0.1:8080")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--timeout", type=int, default=600)
    parser.add_argument(
        "--token",
        default=os.environ.get("OBSERVER_TOKEN", "dev-observer-token"),
        help="observer token for the line's privileged API",
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=Path(__file__).resolve().parent.parent / ".audit" / "demo-realism",
    )
    args = parser.parse_args()

    args.out_dir.mkdir(parents=True, exist_ok=True)
    stamp = datetime.now().strftime("%Y%m%d-%H%M%S")
    scores = []
    results = []
    for index in range(1, args.runs + 1):
        started = time.monotonic()
        state = run_once(args.url, args.token, args.timeout)
        elapsed = time.monotonic() - started
        path = args.out_dir / f"run-{stamp}-{index}.json"
        path.write_text(json.dumps(state, indent=2) + "\n", encoding="utf-8")
        parsed = realism_eval.parse_file(path)
        result = realism_eval.score(parsed, [])
        scores.append(result["realism_score"])
        results.append(result)
        print(
            f"run {index}: {result['realism_score']:.2f}/100 in {elapsed:.1f}s "
            f"({result['work']['care_turns']} care turns) -> {path}"
        )
        for name, component in result["components"].items():
            print(f"  {name}: {component['score']}/{component['max']}")

    median = statistics.median(scores)
    print(f"\nscores: {scores}")
    print(f"median: {median:.2f}/100")
    summary = {
        "runs": scores,
        "median": median,
        "results": results,
    }
    summary_path = args.out_dir / f"run-{stamp}-summary.json"
    summary_path.write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    print(f"summary: {summary_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
