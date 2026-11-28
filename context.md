# Handover context

Last updated: 29 November 2026, from the Windows PC with the RTX 4080 Super.
The conversation-state build is on `feat/conversation-state`, based on
`34fc879`.

This is the first file to read on the Windows PC. It covers what exists, how
to run it, what was measured, and what is still open.

## What Seedha is

A paid voice routing service for India. You tell it the company and the
problem. It finds the right department, calls several entry points in
parallel, navigates the IVR, waits through hold music, and bridges you to a
human who can actually fix it. The promise is not that the queue disappears.
It is that you never sit in it, and you never get bounced to the wrong desk.

The business is per-call routing, not a cut of a refund. Start with Airtel
broadband, because the TRAI escalation ladder is public and the pain is
universal.

## Current state

### The two agents and the line

The demo is three processes plus the services:

| Process | Port | Role |
|---|---|---|
| `seedha-line` | 8080 | line broker, UI, observer API, DTMF, holds, transfers, state machine |
| `seedha-caller` | 8091 debug | the AI assistant calling on the customer's behalf |
| `seedha-care` | 8092 debug | Neha, Priya, and the human Suresh |
| `tools/system1/server.py` | 11502 | Silero VAD + YAMNet detector |
| llama.cpp | 11435 | `qwen3.5-4b` Q4_K_M |
| Chatterbox | 11500 | the generated voices |

The only shared crate is `seedha-line-protocol`, a types-only crate. The
caller and care each own their prompts, tools, history, model client, and TTS
client. `cargo tree -p seedha-caller` and `-p seedha-care` show only the
protocol; neither depends on `seedha-core` or the other agent. The line owns
the media path, the System 1 detector, the conversation state machine, the
DTMF, the hold, the transfers, the transcript, and the evidence.

The line API is `/line/join` (issued a per-role token), `/line/events` (SSE),
`/line/say`, `/line/transfer`, `/line/telemetry`, and `/line/leave`. The UI is
a privileged observer with a separate `OBSERVER_TOKEN`; it can see both agents'
self-reported telemetry for the drawer, but no agent can read the UI or the
other agent's debug endpoint. The agents are started with only the line URL;
the other agent's URL never appears in their environment or config.

### The state machine

`seedha-core/src/conversation.rs` is the shared explicit machine. The states
are `IVR`, `TRANSFERRING`, `HOLD`, `OTHER_SPEAKING`, `LISTENING`, `WAITING`,
`YOUR_TURN`, `SPEAKING`, `AI_CONNECTED`, `HUMAN_CONNECTED`, and `ENDED`.

- Every transition is an event with `at_ms` and `since_ms`; no `sleep` decides
  a state.
- The AI turn gap is 650 ms; the human gap is 1050 ms; both are inside the
  required ranges.
- A mid-turn pause shorter than the gap returns to `OTHER_SPEAKING`; it does
  not grant a turn. Suresh's 800 ms pause is the live case.
- Far-end speech during `SPEAKING` is a barge-in: the line sends `Interrupt`,
  the UI stops the audio, and the machine returns to `LISTENING`.
- `WAITING` past 6 s gets one gentle re-prompt; past 12 s, a polite close.
  Once, not a loop.
- No detector frame means no `YOUR_TURN`. The line never guesses a turn.
- A transition-table test covers the legal edges.

The existing hand-authored level classifier remains as a `TurnClassifier`
implementation for the recorded trace tests.

### The detector

`tools/system1` is a separate Python venv. Silero VAD 6.3 (MIT, ~2 MB) runs on
Torch CPU for speech. YAMNet (Apache-2.0 AudioSet, 4.0 MB model, ~250 MB
TensorFlow runtime) runs on the TF Hub cache for music. YAMNet is the model
that ran. It uses a 960 ms window and 480 ms hop; the line requires two
consecutive windows above 0.2 before `HOLD`. The final config is
`tools/detection/config.json`: VAD 0.5, min speech 120 ms, min silence 200 ms,
music 0.2, two windows, gaps 650/1050, re-prompt 6 s, close 12 s.

PANNs CNN14 (Apache-2.0, ~320 MB) is the intended fallback, but its package
wants a `wget` helper for its labels and checkpoint and failed to import on
this Windows machine. No PANNs number is claimed. The energy/spectral heuristic
is not used.

The frozen set is 32 segments in `tools/detection/fixtures`: generated TTS, the
recorded IVR, the hold music bed, silence, noise, a human-style mid-turn pause,
and a barge-in. The final metrics: fixture 100%, segment classification 100%,
turn F1 1.000, false-early 0%, overlaps 0, decision p95 11 ms, hold start p95
1749 ms, hold end p95 900 ms, per-frame p95 0.80 ms, per-window p95 3.78 ms.
The hill-climb log is `.audit/detection/decision.tsv` (local); one of eight
iterations was kept (the 650/1050 gaps). `tools/detection/README.md` has the
curve.

### The holds, the IVR, and Suresh

The line plays the caller disclosure, the recorded root IVR, presses **5** after
the VAD speech end plus the 900 ms IVR gap, plays the technical IVR, presses
**2** the same way, and reaches the queue. The retention and care menus are
visual losing legs only. No menu offers a human.

The initial queue hold plays the recorded hold message and music for its
natural 11 s. The two transfer holds play the same `hold.wav` from 05:00, after
the spoken message. The declared waits remain 30 s and 90 s. The detector
confirms in about 1.4 s; the `HOLD` state runs the full 30 s or 90 s. The
browser hold and the far-end tap run the lead-in plus the wait (about 31.4 s
and 91.4 s). The result card reports the declared 120 s and two transfers.

Neha and Priya are AI. Suresh is human: no AI disclosure, a natural mid-turn
pause, and "uh, let me pull that up" before the credit reference. His greeting
is two segments. The line classifies the connected kind from the greeting
transcript: an AI disclosure is a veto, and a name-plus-department greeting
with no disclosure reads as a person. Audio alone cannot separate a human from
cloned TTS; that limit is documented and no acoustic classifier is faked. The
production trace path uses the same `HumanDetector`.

The line's status pill shows the detected state: `IVR`, `TRANSFERRING`, `HOLD
m:ss`, `OTHER SPEAKING`, `LISTENING`, `WAITING`, `YOUR TURN`, `SPEAKING`, `AI
CONNECTED`, `HUMAN CONNECTED`, `ENDED`. The five chrome elements and the orbs'
markup, JS, and shader are unchanged.

### The negative controls

- **A, suppressed greeting:** the line skips the connect after the hold; the
  prober never speaks; the call ends `no_answer` after the 12 s close.
- **B, silent hold:** the transfer hold streams silence; `HOLD` is never
  reported; the next role never connects; the call ends `no_hold`.
- **C, barge-in:** far-end speech during the caller's line stops the caller and
  ends `barge_in`.

The evidence is `state-control-a*`, `state-control-b*`, and `state-control-c*`
in `C:\Users\vikk\AppData\Local\Temp\opencode`.

### The live measurements

The full 1280x800 call took 318.4 s (5:18); the 390x667 call 320.0 s. Both
reached `AIRTEL-4821`, 29 November 2026, 10:00-12:00, `CR-3DAY-4821`, two
transfers, and 120 s. The status pill held `HOLD 0:30` and `HOLD 1:30` for
30.22 s and 90.26 s at 1280, and 30.22 s and 90.29 s at 390. The state records
carry 30 000 and 90 000 ms; the state intervals are about 31 s and 91 s with
the final 1 s detector tail. The prober's first line after each hold starts
after the greeting's VAD end plus the gap; the 1280 deltas are 3.6 s and 3.0 s
after the due time, which includes the model and TTS generation. There are 5
caller and 9 far-end speech records and zero overlaps. The realism eval scored
the 1280 transcript 100/100 and the 390 transcript 99.26/100. Zero console
errors; zero horizontal overflow.

The screenshots, state JSON, status logs, and timelines are `state-1280-*`,
`state-390-*`, `state-1280.json`, `state-390.json`, `state-1280-timeline.json`,
and `state-390-timeline.json` in the session temp folder. The 1280 run is
`-ivr`, `-hold30`, `-suresh`, `-result`; the 390 run has `-neha`, `-priya`, and
`-hold90` as well. The 1280 initial queue hold was cut at 5 s by a pre-fix loop
and is not part of the 30/90 assertion; the 390 run has the corrected 11 s
queue hold.

### The tests

- `cargo test --workspace` passes. The core has 139 tests; the protocol 4;
  the line 8; the two agents 5; the e2e 4; the adapters, worker, and API remain
  green. Eight tests are ignored: seven Postgres and the live two-agent e2e.
- `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all
  -- --check` are clean.
- The live two-agent e2e passed three times through the real line protocol:
  214.6 s, 231.7 s, and 203.6 s with the 0.05 hold scale. It starts the line on
  18080 and the agents on 18091/18092, uses the real model/TTS/detector, and
  checks the two transfers, the 120 s wait, the complaint and credit, the
  holds, the closed line log, and zero speech overlaps.
- The text-only harness (`DEMO_NO_AUDIO=1`, `DEMO_HOLD_SCALE=0`) scored
  84/84/84 (median 84). It bypasses the audio and detector; the line logs the
  bypass. It is a dev harness, not the live evidence.
- `tools/independence_smoke.py` reports a full pass/fail matrix: cargo tree,
  the leak scan, the debug-token boundaries, the connection check, the
  unknown-event rejection, the line-log schema, and the live assertions.

### The API, worker, Postgres

The production path is unchanged in structure. `seedha-api` owns the store,
the supervisor, the event bus, and the live runtime; `seedha-worker` owns the
leg runner and the replay; Postgres 16 backs the schema, the Airtel seed, and
the store. The new conversation module and the `HumanDetector` AI-disclosure
veto are in `seedha-core`, so the production trace path consumes the same
signal. The API and worker tests remain green. The demo's events stay in
memory.

## Run it

Start the services once:

```powershell
just llama-fast                 # 4B on 11435
just tts                        # Chatterbox on 11500
tools/system1/run.ps1 --port 11502
```

Then the line and the two agents:

```powershell
# line, UI, observer API
$env:OBSERVER_TOKEN = "observer-secret-2026"
$env:LINE_DETECTOR = "on"
$env:SYSTEM1_URL = "http://127.0.0.1:11502"
$env:LINE_EVIDENCE_DIR = "$env:TEMP\opencode\seedha-line"
cargo run -p seedha-line

# caller
$env:LINE_URL = "http://127.0.0.1:8080"
$env:CALLER_DEBUG_PORT = "8091"
$env:CALLER_DEBUG_TOKEN = "caller-secret"
$env:LLAMA_BASE_URL = "http://127.0.0.1:11435"
$env:LLAMA_MODEL = "qwen3.5-4b"
$env:TTS_URL = "http://127.0.0.1:11500"
cargo run -p seedha-caller

# care
$env:LINE_URL = "http://127.0.0.1:8080"
$env:CARE_DEBUG_PORT = "8092"
$env:CARE_DEBUG_TOKEN = "care-secret"
$env:LLAMA_BASE_URL = "http://127.0.0.1:11435"
$env:LLAMA_MODEL = "qwen3.5-4b"
$env:TTS_URL = "http://127.0.0.1:11500"
cargo run -p seedha-care
```

Open `http://localhost:8080/?token=observer-secret-2026` and press **Connect**.
The demo on 8080 was left stopped after the evidence runs; the services on
11435, 11436, and 11500 were left up. The detector sidecar was left up on
11502.

The three negative controls are `LINE_SUPPRESS_GREETING=1`,
`LINE_HOLD_SILENT=1`, and `LINE_BARGE_IN=1` on the line process. The
`DEMO_NO_AUDIO=1` / `DEMO_HOLD_SCALE=0` harness and `DEMO_DETECTOR=off` are
dev-only and log that they bypass the detector.

## What is not done / limits

- No live call, Twilio, Sarvam, or cloud key is used. The far-end audio tap is
  simulated from the recorded and generated WAVs, not a carrier media stream.
- Human versus AI is text-based (greeting transcript plus connect); audio
  alone cannot separate a human from cloned TTS.
- YAMNet is the only music model measured; PANNs CNN14 did not install its
  package data on Windows.
- The detector needs about 1.4 s of music to confirm a hold. The HOLD state
  starts at that confirmation; the browser hold and the detector tap include
  the lead-in, so the total hold is about 31.4 s and 91.4 s while the state and
  the result card use 30 s and 90 s.
- The 1280 initial queue hold was cut at 5 s by a pre-fix loop; the 30/90
  transfer holds are unaffected, and the 390 run has the fix. The final binary
  has the fix.
- The live call is 5:18, not the earlier 4:35 target; the real holds, the
  detector lead-in, and the model/TTS generation account for the difference.
- The e2e uses a 0.05 hold scale; the 30/90 real-hold evidence is the 1280/390
  live runs.
- The old single-process demo and its measurements are historical. The UI's
  five-chrome structure and the orb shader are unchanged.
- The `just` CLI is not installed on this PC; use the raw `cargo` commands in
  the README if `just` is unavailable.

## Key files

- `crates/seedha-line/src/flow.rs` - the line conductor, holds, transfers,
  turns, evidence, and negative controls.
- `crates/seedha-line/src/ui.html` - the five-chrome observer page; the orbs
  and shader are unchanged.
- `crates/seedha-core/src/conversation.rs` - the state machine.
- `crates/seedha-core/src/human.rs` - the AI-disclosure veto and the
  `observe_connect` greeting classifier.
- `crates/seedha-line-protocol/src/lib.rs` - the shared wire types and the
  closed line-log schema.
- `crates/seedha-caller/src/` - the caller prompt, tools, guard, model, TTS.
- `crates/seedha-care/src/` - the three role prompts, tools, guard, model, TTS.
- `crates/seedha-e2e/tests/two_agent_e2e.rs` - the process-level live e2e.
- `crates/seedha-e2e/tests/independence.rs` - the cargo-tree/protocol/schema
  checks.
- `tools/system1/` - the detector sidecar, venv, and README.
- `tools/detection/` - the frozen set, eval, hill-climb, and live assertions.
- `tools/independence_smoke.py` - the live independence matrix.
