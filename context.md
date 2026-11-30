# Handover context

Last updated: 29 November 2026, from the Windows PC with the RTX 4080 Super.
The request-driven build is on `feat/recorded-demo`, based on `1bb7c1b`.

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

## The dynamic call plan

The request is the input to a typed plan. `seedha-core/src/scenario.rs` is the
System 1 router: a small, local, deterministic classifier that returns one of
six scenarios. The plan owns the desired outcome, the IVR route, the winning
department, the ordered care cast, the tools and facts per role, and the
outcome the line captures. The line executes the plan; the caller gets a
`CallerBrief` with the customer's goal and hashed reference checks; the care
process gets a `RoleBrief` per leg with its persona, task, tools, facts, and
transfer target. The request is no longer just an intake string.

The six scenarios are broadband outage, cancel broadband, new connection,
billing dispute, complaint status, and engineer visit. The first three take
different IVR routes and departments. The live gate for each is
`E2E_SCENARIO=<broadband|cancel|new|billing|status|visit> cargo test -p
seedha-e2e --test two_agent_e2e -- --ignored --nocapture`; `E2E_EXTERNAL=1`
drives an already-running Docker stack.

## Current state

### The two agents and the line

The demo is three processes plus the services:

| Process | Port | Role |
|---|---|---|
| `seedha-line` | 8080 | line broker, UI, observer API, DTMF, holds, transfers, state machine |
| `seedha-caller` | 8091 debug | the AI assistant calling on the customer's behalf |
| `seedha-care` | 8092 debug | the role the plan casts for the current leg |
| `tools/system1/server.py` | 11502 | Silero VAD + YAMNet detector |
| llama.cpp | 11435 | Docker default `qwen3-4b` (Qwen3-4B-Instruct-2507); local dev `qwen3.5-4b` |
| TTS | 11500 | TADA-3B-ML on the GPU path; Piper on the CPU path |

The only shared crate is `seedha-line-protocol`, a types-only crate. The
caller and care each own their prompts, tools, history, model client, and TTS
client. `cargo tree -p seedha-caller` and `-p seedha-care` show only the
protocol; neither depends on `seedha-core` or the other agent. The line owns
the media path, the System 1 detector, the conversation state machine, the
DTMF, the hold, the transfers, the transcript, and the evidence.

The caller is independent at the prompt and tool level too. Its prompt is
built from the `CallerBrief`: the customer's facts and goal, with no care name,
department, transfer count, visit window, AI/human label, or credit order. It
learns names and departments from the greeting and AI versus human from the
line's `TurnContext.connected` plus the greeting. `check_reference` confirms a
reference the caller supplies against the plan's FNV-1a hash; it never reveals
one. A paired check needs both parts. The plaintext values never appear in the
caller's source.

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
that ran. It uses a 960 ms window and a 240 ms hop in the final config; the
line requires two consecutive windows above 0.2 before `HOLD`. The final config
is `tools/detection/config.json`: VAD 0.5, min speech 120 ms, min silence
200 ms, music 0.2, two windows, hop 240 ms, gaps 650/1050, re-prompt 6 s,
close 12 s.

PANNs CNN14 (Apache-2.0, ~320 MB) is the intended fallback, but its package
wants a `wget` helper for its labels and checkpoint and failed to import on
this Windows machine. No PANNs number is claimed. The energy/spectral heuristic
is not used.

The frozen set is 44 segments in `tools/detection/fixtures`: generated TTS, the
recorded IVR, the hold music bed, silence, noise, DTMF, and 12 hard conditions
(speech over music, music with vocals, -18 dBFS speech, clipped speech, a
300 ms backchannel, 600/900/1200 ms human pauses, a 200 ms crossfade, a noise
burst, and a second barge-in). `hashes.json` freezes the 44 files. The final
metrics: fixture 100%, segment classification 100% (44/44), turn F1 1.000
(27 tp), false-early 0%, overlaps 0, decision p95 20 ms, hold start p95
1200 ms, hold end p95 785 ms, per-frame p95 0.82 ms, per-window p95 3.37 ms.
The hill-climb log is `.audit/detection/decision.tsv` (local); 11 iterations
were run and three changes kept (0.36 s hop, 0.24 s hop, 650/1050 gaps).
`tools/detection/README.md` has the curve and the per-condition result.

### The holds, the IVR, and Suresh

The line plays the caller disclosure, the recorded root IVR, presses **5** after
the VAD speech end plus the 900 ms IVR gap, plays the technical IVR, presses
**2** the same way, and reaches the queue. The retention and care menus are
visual losing legs only. No menu offers a human.

The initial queue hold plays the recorded hold message and music for its
natural 11 s. The two transfer holds play the same `hold.wav` from 05:00, after
the spoken message. The declared waits remain 30 s and 90 s. The detector
confirms in about 1.2 s; the `HOLD` state runs the full 30 s or 90 s. The
browser hold and the far-end tap include the lead-in; the pill itself measured
30.0 s and 90.0 s. The result card reports the declared 120 s and two
transfers.

Neha and Priya are AI. Suresh is human: no AI disclosure, a natural mid-turn
pause, and "uh, let me pull that up" before the credit reference. His greeting
is two segments. The line classifies the connected kind from the greeting
transcript: an AI disclosure is a veto, and a name-plus-department greeting
with no disclosure reads as a person. Audio alone cannot separate a human from
cloned TTS; that limit is documented and no acoustic classifier is faked. The
production trace path uses the same `HumanDetector`.

The line's status pill shows the detected state: `IVR`, `TRANSFERRING`, `HOLD
m:ss`, `OTHER SPEAKING`, `LISTENING`, `WAITING`, `YOUR TURN`, `SPEAKING`, `AI
CONNECTED`, `HUMAN CONNECTED`, `ENDED`. The five chrome elements are unchanged.
The orb shader is unchanged; a lost WebGL context now falls back to the CSS orb
core.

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

The clean 1280x800 call took 346.2 s (5:46); the 390x667 call 332.1 s (5:32).
Both reached `AIRTEL-4821`, 29 November 2026, 10:00-12:00, `CR-3DAY-4821`, two
transfers, and 120 s. The status pill held `HOLD 0:30` and `HOLD 1:30` for
30.33 s and 89.95 s at 1280, and 30.25 s and 90.12 s at 390. The state records
carry 30 000 and 90 000 ms. Both runs have the 11 s initial queue hold (11.09 s
and 11.08 s). There are 5 caller and 9 far-end speech records and zero overlaps
in each run. The realism eval scored the 1280 transcript 94/100 and the 390
transcript 96/100. Zero console errors; zero horizontal overflow.

The clean capture set is `state-clean-1280-*` and `state-clean-390-*` (intake,
ivr, hold1, hold2, priya, suresh, result, drawer), with state, status, and
timeline JSON beside it. `hold1` and `hold2` show `HOLD 0:15` and `HOLD 0:45`
at real hold scale 1.0. The result card sits above the caption; 800 ms after
the outcome the caption is hidden and the card does not intersect its box. The
label is `VISIT`. The 0.05 UI diagnostic (fresh page) found both orb canvases
with live WebGL2 contexts and `data-webgl="true"` at load, Priya, and Suresh;
the broken gray square was the capture harness's `--use-gl=swiftshader` flag.
The page now also falls back to the CSS orb core on context loss. The earlier
390 real-hold evidence is preserved as `state-390-prev-toolhash.json` and
`state-390-timeline-prev-toolhash.json`; the default `state-390.*` files hold
the clean run used by the smoke.

### The tests

- `cargo test --workspace` passes. The core has 139 tests; the line 10; the
  caller 14; the care 6; the protocol 4; the e2e 6 independence tests plus the
  ignored live call; the adapters, worker, and API remain green. Eight tests are
  ignored: seven Postgres and the live two-agent e2e.
- `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all
  -- --check` are clean.
- The live two-agent e2e passed three times before the hashed tool change
  (211.1 s, 214.6 s, 211.1 s) and again after it (209.6 s) with the 0.05 hold
  scale. It starts the line on 18080 and the agents on 18091/18092, uses the
  real model/TTS/detector, and checks the two transfers, the 120 s wait, the
  complaint and credit, the holds, the closed line log, and zero speech
  overlaps.
- `tools/detection/eval.py` still exits 0: 44/44 segments, turn F1 1.000,
  0 false-early, 0 overlaps, hold start p95 1200 ms, hold end p95 785 ms.
- The text-only harness (`DEMO_NO_AUDIO=1`, `DEMO_HOLD_SCALE=0`) last scored
  78/78/64 (median 78) on the goal-only prompt. It bypasses the audio and
  detector; the line logs the bypass. It is a dev harness, not the live
  evidence.
- `tools/independence_smoke.py` reports a full 21/21 pass/fail matrix: cargo
  tree, the transcript and line-log leak scans, static scans of the caller
  prompt, `tools.rs`, guard and fallback against the care plan, the care sources
  against the raw intake, the caller tool behavior, the debug-token boundaries,
  the connection check, the unknown-event rejection, the line-log schema, and
  the live assertions.

### The API, worker, Postgres

The production path is unchanged in structure. `seedha-api` owns the store,
the supervisor, the event bus, and the live runtime; `seedha-worker` owns the
leg runner and the replay; Postgres 16 backs the schema, the Airtel seed, and
the store. The new conversation module and the `HumanDetector` AI-disclosure
veto are in `seedha-core`, so the production trace path consumes the same
signal. The API and worker tests remain green. The demo's events stay in
memory.

## Run it

The judge path is one command from the repository root:

```bash
docker compose up
```

The first run builds the images and downloads the 4B GGUF once to
`./models/model.gguf` (about 2.5 GB); later runs reuse it. No `.env`, tokens, or
host services are required; every setting has a code default, and the line
injects the observer token. Use `--build` after changing the code. The stack
runs the line, caller, care, System 1, Piper TTS, and llama.cpp. The agents wait
for the model health before they connect and then use the real model. The care
tools run from the care state, so the line test, complaint, visit, and billing
transfer follow one protocol for every model. The default sampling profile is
temperature 0.2, 128 max tokens, top-p 0.9, top-k 40, min-p 0.05, repeat 1.05.
While a model generates, the status pill shows `CALLER CHECKING` or
`PRIYA CHECKING`. The deterministic lines remain for local development runs
without a model. The detector, holds, transfers, independence, and UI are
unscripted. The local run below is the full Chatterbox plus 4B path.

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

Open `http://localhost:8080` (the line injects the observer token; the
`?token=...` form still works) and press **Connect**.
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
- The frozen set is synthetic and small (44 segments); 100% is not a claim of
  universal detector accuracy.
- The detector needs about 1.2 s of music to confirm a hold. The HOLD state
  starts at that confirmation; the browser hold and the detector tap include
  the lead-in, while the state and the result card use 30 s and 90 s.
- Both live runs have the 11 s initial queue hold; the 30/90 transfer holds are
  unaffected.
- The live call is 5:46 at 1280 and 5:32 at 390, not the earlier 4:35 target;
  the real holds, the detector lead-in, and the model/TTS generation account
  for the difference.
- The e2e uses a 0.05 hold scale; the 30/90 real-hold evidence is the clean
  1280/390 captures at scale 1.0. The orb diagnostic uses 0.05 and is labeled.
- The WebGL capture harness uses `--use-gl=angle --use-angle=swiftshader`. The
  old `--use-gl=swiftshader` flag loses both contexts in this Chromium. The page
  removes `data-webgl` and shows the CSS orb core if a context is lost.
- The result card's bottom offset is measured from the caption's top when the
  outcome arrives; a later viewport resize does not re-measure it.
- The caller's close is detected from a natural sign-off after the credit; a
  caller that never signs off ends at the turn budget.
- If the model is unreachable, the scripted fallback speaks generically and
  does not exercise the tools; it is a safety net.
- The old single-process demo and its measurements are historical. The UI's
  five-chrome structure and the orb shader are unchanged.
- The `just` CLI is not installed on this PC; use the raw `cargo` commands in
  the README if `just` is unavailable.

## Key files

- `crates/seedha-line/src/flow.rs` - the line conductor, holds, transfers,
  turns, evidence, and negative controls.
- `crates/seedha-line/src/ui.html` - the five-chrome observer page; the orb
  shader is unchanged, with a CSS fallback on context loss.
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
