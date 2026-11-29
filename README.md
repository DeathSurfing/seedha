# Seedha

Seedha is a paid voice routing service for India. You tell it the company and
the problem. It finds the right department, calls several entry points in
parallel, navigates the IVR, waits through hold music, and bridges you to a
human who can actually fix it.

The promise is not that the queue disappears. It is that you never sit in it,
and you never get bounced to the wrong desk.

## Status: the request-driven build

The demo is two independent agent processes on a real line broker. The caller
(`seedha-caller`) is the AI assistant phoning on the customer's behalf. The care
side (`seedha-care`) acts whichever role the line casts for the current leg.
The line broker (`seedha-line`) owns the media path, the System 1 detector, the
state machine, DTMF, hold, transfers, and the transcript. The agents share no
crate except `seedha-line-protocol`; neither can read the other's prompts,
tools, history, model output, telemetry, or future lines. `cargo tree -p
seedha-caller` and `-p seedha-care` show only the protocol crate, and the smoke
test checks it.

The request is now the input to a typed call plan, not just an intake string.
`seedha-core/src/scenario.rs` is the System 1 router: a small, local,
deterministic classifier that reads the customer's words and returns one
scenario. The plan carries the desired outcome, the IVR route, the department,
the ordered cast of care roles, the tools and facts each role may use, and the
outcome the line must capture. Six scenarios are wired:

| Request | IVR route | Winning department | Outcome |
|---|---|---|---|
| Broadband outage | 5, then 2 | broadband technical -> billing | complaint ID, visit, 3-day credit |
| Cancel broadband | 2, then 1 | retention | cancellation reference, final bill date |
| New connection | 1, then 1 | new connections | order ID, installation date |
| Billing dispute | 3, then 1 | billing | credit reference, amount |
| Complaint status | 7, then 1 | complaint desk | complaint reference, status |
| Engineer visit | 5, then 2 | broadband technical | visit reference, window |

The line sends the caller a `CallerBrief` with the customer's goal and only
the customer's own facts; the brief carries FNV-1a hashes of the references the
caller may verify, never the plaintext IDs. The line sends the care process a
`RoleBrief` per leg with the persona, task, tools, facts, and transfer target.
The caller still learns each agent's name and department from the greeting, and
AI versus human from the line's `TurnContext.connected` and the greeting. It
contains no care name, department, transfer count, visit window, AI/human label,
or credit order.

The line serves the UI and the line API on `8080`. The caller and care debug
endpoints are on `8091` and `8092` with separate tokens. The System 1 detector
is on `11502`, llama.cpp is on `11435`, and the TTS sidecar is on `11500`. The
agents are started with only the line URL; no agent URL appears in the other's
config.

The detector is the point of the build. The prober is not called after a
message. The line plays the next agent's greeting, the detector hears the
far-end speech, the turn gap passes, and only then does the line grant the
caller a turn. If the detector cannot confirm the hold, the transfer never
advances. If the detector is unreachable, the line refuses to guess a turn.

### The state machine

`seedha-core/src/conversation.rs` has the explicit machine shared by the demo
and production. The states are `IVR`, `TRANSFERRING`, `HOLD`, `OTHER_SPEAKING`,
`LISTENING`, `WAITING`, `YOUR_TURN`, `SPEAKING`, `AI_CONNECTED`,
`HUMAN_CONNECTED`, and `ENDED`. Every change is an event with a timestamp; no
`sleep` decides a state. A transition-table test covers the legal edges.

- `OTHER_SPEAKING` to `LISTENING` on the VAD speech end, then `YOUR_TURN` when
  the turn gap passes. The gap is 650 ms for an AI far end and 1050 ms for a
  human far end, chosen from the connected kind.
- A mid-turn pause shorter than the gap returns to `OTHER_SPEAKING` instead of
  granting a turn. The model's own mid-turn pause is the live case.
- Far-end speech during `SPEAKING` is a barge-in: the line stops the speaker,
  records the interrupt, waits 500 ms of silence, and grants the interrupted
  agent a turn with the interruption transcript. The agent answers from its
  model. Both directions are wired; `LINE_BARGE_IN=1` injects the two
  demonstration interruptions.
- `WAITING` past 6 s gets one re-prompt; past 12 s, a polite close. It happens
  once, not in a loop. The negative control exercises the close.
- No detector frame means no far-end speech end, so no `YOUR_TURN`.

The old hand-authored `classify(transcript, speech, music)` path remains as a
`TurnClassifier` implementation for the recorded trace tests.

### The System 1 audio layer

`tools/system1` is a free local Python sidecar on `11502`, in its own venv.

| Layer | Model | Licence | Size |
|---|---|---|---|
| Speech | Silero VAD 6.3 | MIT | ~2 MB |
| Music | YAMNet (AudioSet), TensorFlow Hub | Apache-2.0 (AudioSet) | 4.0 MB model |

YAMNet is the model that ran. It uses a 960 ms window and a 240 ms hop in the
final config, so the music decision takes about 1.2 s. The hop is configurable
with `SYSTEM1_HOP_MS`; the window is fixed. The line requires two consecutive
music windows before `HOLD`. PANNs CNN14 (Apache-2.0, ~320 MB) is the intended
fallback, but its Python package expects a `wget` helper and downloads its
labels and checkpoint externally; the import failed on this Windows machine, so
no PANNs number is claimed. The energy/spectral heuristic is not used.

The protocol pushes 16 kHz mono int16 PCM over HTTP with call-relative
timestamps. Per 20 ms frame the sidecar returns `{speech, music, silence,
energy}`; it also returns the music windows, the confirmed start, and the
frame/window inference latency. The `/health` endpoint reports the model,
licence, size, sample rate, window, hop, confidence, and window count. After
the first TensorFlow Hub cache, it runs offline.

### The detector result

The frozen set is 44 segments built by concatenating generated TTS, the
recorded IVR, the hold music bed, known silence and noise, DTMF, and the hard
cases. The true boundaries are exact because every segment is built by
concatenation; `fixtures/hashes.json` freezes all 44 files before a measurement
starts. Twelve conditions are hard: speech over hold music, music with vocals,
speech at about -18 dBFS, clipped speech, a 300 ms backchannel followed by a
continuation, human pauses at 600/900/1200 ms, a 200 ms DTMF tone, a 200 ms
music-to-speech crossfade, a noise burst, and a second barge-in.

The final config is `tools/detection/config.json`:

```json
{
  "vad_threshold": 0.5,
  "min_speech_ms": 120,
  "min_silence_ms": 200,
  "music_confidence": 0.2,
  "music_windows": 2,
  "hop_ms": 240,
  "ai_gap_ms": 650,
  "human_gap_ms": 1050,
  "reprompt_ms": 6000,
  "close_ms": 12000
}
```

| Metric | Target | Final |
|---|---|---|
| Fixture accuracy | 100% | 100% (6/6) |
| Segment classification | 100% | 100% (44/44) |
| Turn-decision F1 | >= 0.95 | 1.000 (27 tp) |
| False-early rate | 0 | 0% |
| Overlaps | 0 | 0 |
| Decision latency p95 after the speech end | < 300 ms | 20 ms |
| Hold start latency p95 | < 2 s | 1200 ms |
| Hold end latency p95 | < 2 s | 785 ms |
| Per-frame / per-window inference p95 | report | 0.82 ms / 3.37 ms |

Per condition, from `.audit/detection/hard-final.json`:

| Condition | Segments | Correct | Turns | Early | Overlaps |
|---|---|---|---|---|---|
| speech | 19 | 19 | 19/19 | 0 | 0 |
| hold | 7 | 7 | - | 0 | 0 |
| silence | 5 | 5 | - | 0 | 0 |
| speech-over-music | 1 | 1 | 1/1 | 0 | 0 |
| music-vocals | 1 | 1 | - | 0 | 0 |
| quiet-18db | 1 | 1 | 1/1 | 0 | 0 |
| clipped | 1 | 1 | 1/1 | 0 | 0 |
| backchannel-300 | 1 | 1 | 1/1 | 0 | 0 |
| human-pause-600 | 1 | 1 | 1/1 | 0 | 0 |
| human-pause-900 | 1 | 1 | 1/1 | 0 | 0 |
| human-pause-1200 | 1 | 1 | 1/1 | 0 | 0 |
| dtmf | 1 | 1 | - | 0 | 0 |
| crossfade-200 | 1 | 1 | 1/1 | 0 | 0 |
| noise-burst | 1 | 1 | - | 0 | 0 |
| barge-in | 1 | 1 | - | 0 | 0 |
| barge-in-2 | 1 | 1 | - | 0 | 0 |

The hill-climb ran the baseline plus 11 iterations. It kept the 0.36 s hop
(hold start 3360 -> 1320 ms), the 0.24 s hop (1320 -> 1200 ms), and the
650/1050 ms gaps. It reverted music confidence 0.25 (hold start 2880 ms, target
failed) and 0.15, VAD 0.55 and 0.45, min silence 150 and 250 ms, min speech
100 ms (numerically identical), and three music windows (hold start 6480 ms,
target failed). The 0.24 s hop was chosen instead of the two-stage energy gate.
`eval.py` returns exit 1 when any line of the gate is missed.
`tools/detection/README.md` has the curve; `.audit/detection/decision.tsv` is
the local decision log.

### The line, the holds, and the transfers

The line plays the caller disclosure, then walks the plan's recorded IVR route.
For the broadband outage that is the root menu, press **5** (broadband and
internet) after the VAD speech end plus the 900 ms IVR gap, then the technical
menu, press **2** the same way. A cancellation presses **2** then **1** into the
retention menu. A new connection presses **1** then **1** into the sales menu. A
billing dispute presses **3** then **1**. A complaint status check presses **7**
then **1**. The line reads the menu options from the recorded clip; the plan
owns only the chosen digit and label. The retention and care menus remain
visual losing legs.

The initial queue hold plays the recorded hold message and music for its
natural 11 s. Each transfer hold plays the same `hold.wav` from 05:00, after the
spoken hold message, so the detector hears the music bed. The broadband plan
declares 30 s and 90 s; the single-leg plans have no transfer hold. The detector
confirms the music in about 1.2 s; the `HOLD` state then runs for the declared
wait. The browser hold and the far-end tap include the confirmation lead-in
before the pill starts. The result card reports the plan's declared wait and
transfer count.

The care cast comes from the plan. The broadband plan casts Neha (front office,
AI), Priya (broadband technical, AI), and Suresh (billing and retention,
human). The cancellation plan casts Suresh (retention, human). The new-connection
plan casts Neha (new connections, AI). The billing-dispute plan casts Suresh
(billing, human). The complaint-status plan casts Priya (complaint desk, AI).
The engineer-visit plan casts Priya (broadband technical, AI). A human role is
forced to `Human`; an AI role is classified from its greeting transcript, not
from audio: an AI disclosure is a veto, and a name-plus-department greeting
with no disclosure reads as a person. The caller receives only the line's
connected kind and the greeting; it is not told who is who in its prompt. Audio
alone cannot separate a person from a cloned TTS voice, and the docs say so.
The same `HumanDetector` is used by the production trace path.

### The negative controls

- **A, suppressed greeting:** the line skips the connect after the hold. The
  prober never speaks, the 6 s re-prompt is a line-level notice, and the 12 s
  close ends the call `no_answer`.
- **B, silent hold:** the transfer hold streams silence. `HOLD` is never
  reported, the next role never connects, and the call ends `no_hold`.
- **C, barge-in:** the caller interrupts Priya's visit offer and Priya
  interrupts the caller's credit line. The line stops the speaker, records the
  interrupt, waits 500 ms of silence, and the interrupted agent answers from its
  model. The call continues; the barge is a capability, not a call-ending
  control. The two recorded interruptions are gated to the broadband plan
  (`barge_demo`), because their audio names a complaint and a visit. The
  detector-driven barge path itself is unchanged for every plan.

The evidence is in `state-control-a*`, `state-control-b*`, and
`.audit/model-hillclimb/runs/e2e-barge-both-2.json`.

### The live runs

The original clean 1280x800 broadband call took 346.2 s (5:46) with real holds;
the 390x667 call took 332.1 s (5:32). Both reached `AIRTEL-4821`, 29 November
2026, 10:00-12:00, `CR-3DAY-4821`, 2 transfers, and 120 s. The pill held `HOLD
0:30` and `HOLD 1:30` for 30.33 s and 89.95 s at 1280, and 30.25 s and 90.12 s
at 390. The detector timeline shows 30 000 ms and 90 000 ms HOLD state
intervals. Both runs have the 11 s initial queue hold (11.09 s and 11.08 s).
There are 5 caller
and 9 far-end speech records and zero overlaps in each run. The realism eval
scored the 1280 transcript 94/100 and the 390 transcript 96/100. There were
zero console errors and no horizontal overflow.

The clean capture set is `state-clean-1280-*.png` and `state-clean-390-*.png`
(intake, ivr, hold1, hold2, priya, suresh, result, drawer), with the state,
status, and timeline JSON beside it. `hold1` and `hold2` show `HOLD 0:15` and
`HOLD 0:45` at real hold scale 1.0. The result card sits above the caption;
800 ms after the outcome the caption is hidden and the card does not intersect
its box. The label is `VISIT`. The UI diagnostic ran the same page at 0.05 hold
scale in a fresh browser: both orb canvases had live WebGL2 contexts and
`data-webgl="true"` at load, at Priya, and at Suresh; the result caption was
hidden with no card intersection. The broken gray orbs were the capture
harness's `--use-gl=swiftshader` flag; the page now also falls back to the CSS
orb core if a context is lost. The earlier 390 real-hold evidence is preserved
as `state-390-prev-toolhash.json` and `state-390-timeline-prev-toolhash.json`;
the default `state-390.*` files now hold the clean run used by the smoke.

### Verification

- `cargo test --workspace` passes. The core has 149 tests; the line 10; the
  caller 14; the care 21; the protocol 4; the e2e 6 independence tests plus the
  ignored live call; the adapters, worker, and API remain green. There are 8
  ignored tests: seven Postgres and the live two-agent e2e.
- `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all
  -- --check` are clean.
- The dynamic live e2e ran on the GPU stack with TADA-3B-ML and qwen3-4b, at
  `DEMO_HOLD_SCALE=0.05`, `LINE_BARGE_IN=0`. Each row passed the full gate: the
  plan id, the labelled outcome and reference, the transfer count, the declared
  wait, the DTMF digits, the care cast, the initial hold, the closed line log,
  and zero near/far speech overlaps.

  | Scenario | Route | Wait | Outcome | Wall |
  |---|---|---|---|---|
  | `broadband_outage` | 5, 2 | 120 s, 2 transfers | `COMPLAINT` / `AIRTEL-4821` | 318.2 s |
  | `cancel_broadband` | 2, 1 | 0, 0 transfers | `CANCELLATION` / `CANCEL-7788` | 158.3 s |
  | `new_connection` | 1, 1 | 0, 0 transfers | `ORDER` / `ORDER-5521` | 169.9 s |
  | `billing_dispute` | 3, 1 | 0, 0 transfers | `CREDIT` / `CREDIT-9911` | 117.6 s |
  | `complaint_status` | 7, 1 | 0, 0 transfers | `STATUS` / `CMP-3391` | 100.0 s |
  | `engineer_visit` | 5, 2 | 0, 0 transfers | `VISIT` / `VISIT-2210` | 131.2 s |

  The same broadband gate with `LINE_BARGE_IN=1` passes at 257.9 s with 2
  interrupts (caller into the care line and far end into the caller line) and
  2 turns with `gap_ms: 500`. The earlier broadband-only runs (211.1 s, 214.6 s,
  211.1 s, 209.6 s) remain historical evidence for paths this build preserves.
- `tools/detection/eval.py` still exits 0: 44/44 segments, turn F1 1.000,
  0 false-early, 0 overlaps, hold start p95 1200 ms, hold end p95 785 ms.
- The text-only harness, `DEMO_NO_AUDIO=1` and `DEMO_HOLD_SCALE=0`, is a dev
  harness: it bypasses the audio and the detector, and the line logs that
  bypass. The live transcript, not the harness, is the evidence.

## Run it with Docker

The submission stack starts with one command. There are no host services and no
manual setup:

```bash
docker compose up
```

The first run builds the images and downloads the 4B model once into
`./models/model.gguf` (Qwen3-4B-Instruct-2507 Q4_K_M, about 2.5 GB). Later runs
reuse that file. No `.env`, tokens, or secrets are required: every setting has a code
default, and the line injects the observer token into the page.
`docker compose up --build` forces a rebuild after changing the code.

Open <http://localhost:8080> and press **Connect**. The request box drives the
call plan. The sample is the broadband outage; try `cancel my wifi`, `new
broadband connection`, `billing dispute about an extra charge`, `what is the
status of my complaint`, or `book an engineer`. A full broadband call takes
about 5:30 with the real 30 s and 90 s holds; the single-leg plans are shorter.
The UI shows the route in the keypad, the cast as each role joins, and the
labelled outcome in the result card. The started event carries the chosen plan
and department for the observer and the evidence.

### GPU path

The local GPU demo adds the CUDA override:

```bash
docker compose -f docker-compose.yml -f docker-compose.gpu.yml up -d --build
```

Both llama.cpp and the TTS sidecar run on the GPU. The live voice is TADA-3B-ML,
a speech model that clones four Indic Parler reference voices. The reference
clips are in `assets/audio/tada/refs/`, generated once by Indic Parler. TADA
speaks one autoregressive step per text token, so a live line takes about 2–3 s
instead of the 6–12 s a frame-based TTS needs. The 8.9 GB TADA-3B weights are in
`./models/tada-3b`; the 2.1 GB codec is in `./models/hf-cache`; the Llama 3.2
tokenizer is the public `NousResearch/Llama-3.2-1B` mirror in
`./models/llama-tokenizer`. Generated lines are cached by voice and text in
`./models/tts-cache`, so a replay is instant. TADA's weights are under the Llama
3.2 Community Licence; the reference voices are Apache-2.0 Indic Parler output.
The default CPU stack keeps Piper, so the judge path needs no GPU, token, or
secret. `tools/parler` remains the slower Apache-2.0 fallback; TADA-1B is the
lighter GPU option (`TADA_MODEL_DIR=/models/tada-1b`). The GPU override enables
the two-interruption barge demo by default for the broadband plan;
`LINE_BARGE_IN=0` disables it.

The GPU weights are not committed. On a fresh checkout:

```powershell
hf download HumeAI/tada-3b-ml --local-dir models/tada-3b
$env:HF_HOME = "$PWD\models\hf-cache"
hf download HumeAI/tada-codec --include "encoder/*" "decoder/*" "aligner/*"
hf download NousResearch/Llama-3.2-1B tokenizer.json tokenizer_config.json special_tokens_map.json --local-dir models/llama-tokenizer
```

The root `docker-compose.yml` starts:

- `line` on 8080: the UI, line API, detector-driven state machine, holds, and
  transfers.
- `caller` and `care`: the two independent agent processes.
- `system1` on 11502: Silero VAD plus YAMNet.
- `tts` on 11500: Piper on the CPU path; TADA-1B cloning the Parler references on
  the GPU override.
- `model-init` and `llm`: the lazy GGUF download and the local llama.cpp server
  on 11435.

The agents wait for the model to be healthy before they connect, so the first
call uses the real model. Both agents generate every spoken line from their
prompts. The model calls lookup, line test, complaint, visit, credit, and
transfer as tools; when the 4B speaks one of those actions without a tool call,
the line executes the action from the spoken line, so the model still drives the
call. Guard rejections are retried with a correction note, not a scripted line.
The default sampling profile is temperature 0.2,
128 max tokens, top-p 0.9, top-k 40, min-p 0.05, and repeat penalty 1.05. While
a model is generating, the status pill shows `CALLER CHECKING` or
`PRIYA CHECKING` instead of dead air. To use a different GGUF, set `MODEL_URL`
(and optionally `LLAMA_MODEL`) or put your file at `models/model.gguf`; the
download is skipped when that file exists. The deterministic lines remain
available for local development runs that start without a model.

The host line demo below is the development path; it is not required for the
Docker check.

`docker compose down` stops the stack. `docker compose logs -f` follows it.
`docker compose --profile db up -d postgres` starts the production Postgres on
5433; it is not part of the demo.

## Run the line demo

### One-time services

```powershell
# llama.cpp, fast 4B on 11435
just llama-fast

# Piper TTS on 11500
just tts

# System 1 detector on 11502 (separate venv)
tools/system1/run.ps1 --port 11502
```

The detector venv is documented in `tools/system1/README.md`. It is separate
from the TTS venv; do not install the System 1 packages into 11500's
environment.

### The three processes

The line must be up first; the agents retry the join for 60 s.

```powershell
# terminal 1, the line broker and the UI
$env:OBSERVER_TOKEN = "observer-secret-2026"
$env:LINE_DETECTOR = "on"
$env:SYSTEM1_URL = "http://127.0.0.1:11502"
$env:LINE_EVIDENCE_DIR = "$env:TEMP\opencode\seedha-line"
cargo run -p seedha-line

# terminal 2, the caller
$env:LINE_URL = "http://127.0.0.1:8080"
$env:CALLER_DEBUG_PORT = "8091"
$env:CALLER_DEBUG_TOKEN = "caller-secret"
$env:LLAMA_BASE_URL = "http://127.0.0.1:11435"
$env:LLAMA_MODEL = "qwen3.5-4b"
$env:TTS_URL = "http://127.0.0.1:11500"
cargo run -p seedha-caller

# terminal 3, the care side
$env:LINE_URL = "http://127.0.0.1:8080"
$env:CARE_DEBUG_PORT = "8092"
$env:CARE_DEBUG_TOKEN = "care-secret"
$env:LLAMA_BASE_URL = "http://127.0.0.1:11435"
$env:LLAMA_MODEL = "qwen3.5-4b"
$env:TTS_URL = "http://127.0.0.1:11500"
cargo run -p seedha-care
```

Open `http://localhost:8080` (the line injects the observer token; the
`?token=...` form still works), keep the sample request or edit it, and press
**Connect**. The page drives only the line's
privileged observer API; it never reads an agent's private state. The line's
UI is the previous five-chrome stage: the brand, the status pill, Mute, the
one-line synthetic-demo disclosure, and Transcript. The orb shader is
unchanged; a lost WebGL context now falls back to the CSS orb core.

The status pill shows the detected line state: `IVR`, `TRANSFERRING`, `HOLD
m:ss`, `OTHER SPEAKING`, `LISTENING`, `WAITING`, `YOUR TURN`, `SPEAKING`, `AI
CONNECTED`, `HUMAN CONNECTED`, and `ENDED`.

A full call takes about 5:30 to 5:45 with the real 30 s and 90 s holds. The dev-only
`DEMO_HOLD_SCALE=0` and `DEMO_NO_AUDIO=1` bypass the detector; the line logs
that. `DEMO_DETECTOR=off` (or `LINE_DETECTOR=off`) is for unit tests only. A
live run logs that the detector was on. `LINE_HOLD_SILENT=1` and
`LINE_SUPPRESS_GREETING=1` are the two silent-path controls. `LINE_BARGE_IN=1`
runs the two-interruption barge call; the line records both interrupts and
grants each interrupted agent a turn after 500 ms of silence.

### The live two-agent e2e

```powershell
cargo build -p seedha-line -p seedha-caller -p seedha-care
$env:E2E_SCENARIO = "cancel"   # broadband | cancel | new | billing | status | visit
cargo test -p seedha-e2e --test two_agent_e2e -- --ignored --nocapture
```

It starts the line on `18080` and the two agents on `18091`/`18092`, drives the
line's observer API, and asserts the plan id, the labelled outcome and reference,
the transfer count, the declared wait, the DTMF digits, the care cast, the
closed line log, the holds, and zero speech overlaps. It uses the real line
protocol; it never calls into an agent. To drive an already-running stack
instead, set `E2E_EXTERNAL=1` (default `http://127.0.0.1:8080`,
`dev-observer-token`); `E2E_LINE` and `E2E_OBSERVER` override them.

### Why the agents are independent

The only shared crate is `seedha-line-protocol`, a types-only crate. The
`tools/independence_smoke.py` matrix checks:

- `cargo tree` for both agents has no `seedha-core` and no other agent.
- The line log uses only `audio`, `transcript`, `dtmf`, `state`, `connect`,
  `turn`, and `interrupt`.
- Private prompt, config, and intake strings do not appear in the line log or
  the other side's received transcript. The spoken request and the reference
  values are excluded.
- A static scan of the caller's prompt, `tools.rs`, guard, and fallback finds
  no care name, department, transfer count, visit window, AI/human label,
  `AIRTEL-` prefix, or `CR-3DAY` prefix. The production source stores only
  FNV-1a hashes of the references the caller may check. The same scan of the
  care sources finds no raw intake.
- `lookup_customer` returns only the customer profile. `check_reference`
  confirms a reference the caller supplies, against the plan's hash; it never
  reveals one. A paired check needs both parts. No tool reveals an ID the caller
  did not supply.
- The caller guard validates a spoken reference against `care_said`, not a
  constant. The scripted fallback has no care names.
- The caller learns AI versus human only from `TurnContext.connected` and the
  greeting; the prompt names no role.
- The Rust independence rows pass in `cargo test --workspace`; the Python smoke
  is the live companion and reads the last host capture. The full matrix was
  21/21 on that capture.
- The care debug endpoint refuses the caller's token and the caller's endpoint
  refuses the care token. The observer API refuses an agent token.
- Each agent's established connections go only to the line and its own
  model/TTS; there is no agent-to-agent port.
- An unknown line event is rejected by the protocol and the line.
- The broadband call completes with 2 transfers, 2 minutes, and no overlap.

The caller's model is a transcriber, so a one-character slip (`AIRTTEL-4821`)
is corrected to a reference the far end actually said; a reference the far end
never said (`AIRTEL-0000`) is still rejected. The correction uses only the
caller's own heard transcript.

The UI may see both agents' self-reported telemetry, including the tool results
behind each spoken line. The default transcript hides that detail; it stays in
`/api/evidence` and the debug endpoints. It is a privileged observer with its own
token; no agent can read it.

## Voices, model, and offline

The GPU path uses TADA-3B-ML in `tools/tada/tts_server.py`. It clones four Indic
Parler reference voices generated once from the Apache-2.0 Indic Parler-TTS
model: Neha, Priya, Suresh, and the caller assistant. The reference clips are in
`assets/audio/tada/refs/`; the server caches one prompt per voice. TADA runs one
autoregressive step per text token, so it is much faster than a fixed-frame-rate
TTS. It is trained on Llama 3.2 and its weights are under the Llama 3.2 Community
Licence; the codec is `HumeAI/tada-codec`. The default CPU path uses Piper
(`tools/piper/`) with an espeak-ng fallback. The voices are generated, not a real
person. The IVR and hold are our own synthetic audio.

The local development model is `qwen3.5-4b` on `127.0.0.1:11435`, Q4_K_M,
through llama.cpp. The Docker default is `qwen3-4b` (Qwen3-4B-Instruct-2507) on
the same internal port. The agents each use their own model client. The model
choice, context, and latency measurements are otherwise unchanged from the
earlier build.

Once llama.cpp, the GGUF, the TADA-3B weights and codec or Piper voices, and the
System 1 TF Hub cache are on disk, the demo needs no network. There is no
Ollama, Twilio, Sarvam, or cloud model in the path. The IVR and hold are our
own synthetic Airtel-style audio. No live call is placed. The far-end audio tap
is simulated from the recorded and generated WAVs; it is not a real media
stream. The hold's detector feed is the music bed from the same hold asset,
starting after the spoken message.

## Limits

- The far-end tap is simulated. The line feeds each recorded or generated WAV
  to the detector at playback pace; it is not a carrier media stream.
- Human versus AI is decided from the greeting transcript plus the connect
  event. Audio alone cannot separate a human from cloned TTS, and no acoustic
  classifier is faked.
- YAMNet is the only music model measured. PANNs CNN14 did not install its
  package data on this Windows machine; the fallback is reported as not run.
- The frozen set is synthetic and small (44 segments). The 100% is on that set,
  not a claim of universal detector accuracy.
- The detector needs about 1.2 s of music to confirm a hold. The `HOLD` state
  starts after that confirmation. The browser hold and the detector tap include
  that lead-in, while the state and the result card use the declared 30 s and
  90 s.
- Both live runs have the fixed 11 s initial queue hold; the 30/90 transfer
  holds are unaffected.
- The live call is 5:46 at 1280 and 5:32 at 390, not the earlier 4:35 target.
  The real holds, the detector lead-in, and the model/TTS generation account
  for the difference.
- The e2e uses a 0.05 hold scale to keep the suite fast; it is not the 30/90
  real-hold evidence. The clean 1280/390 captures use real hold scale 1.0; the
  orb diagnostic uses 0.05 and is labeled as such.
- The fast decision layer is a typed classifier, not the Layla model. Layla was
  not found in this repository, the worktrees, or the OpenCode storage, so the
  intended fast-decision layer is implemented as `seedha-core/src/scenario.rs`:
  weighted request features return a complete plan. A model-backed router can
  replace `route` without touching the line or the agents.
- The six scenarios are a fixed catalogue. A request outside it falls back to
  the broadband outage plan. Adding a scenario means adding a plan and, when a
  new capability is needed, a care tool; the model never invents the plan.
- The care cast is selected from the plan, not generated at runtime. The role
  prompt is generated from the `RoleBrief`.
- The single-leg plans may use the account on file without a second mobile
  challenge; the broadband technical path keeps the mobile challenge.
- The two recorded barge interruptions are broadband-only because their audio
  names a complaint and a visit. The detector-driven barge path is unchanged.
- The WebGL capture harness uses `--use-gl=angle --use-angle=swiftshader`. The
  old `--use-gl=swiftshader` flag loses both contexts in this Chromium. The page
  also removes `data-webgl` and shows the CSS orb core if a context is lost.
- The result card's bottom offset is measured from the caption's top when the
  outcome arrives; a viewport resize after that does not re-measure it.
- The caller's close is detected from a natural sign-off after the outcome
  reference. A caller that never signs off ends at the line's turn budget
  instead of producing an outcome.
- If the model is unreachable, the scripted fallback follows the plan's gates
  and speaks the plan's references; it is a safety net, not the verified path.
- The line log and the other side's transcript are checked; the privileged
  observer state is not part of the leak scan because the UI is allowed to see
  the request and tool telemetry.
- The old single-process demo is gone. The previous realism/UI measurements in
  this repository's history were taken on that build; the new measurements are
  the ones above. The UI's five-chrome structure and the orb shader are
  unchanged.

## Commands

```bash
cargo test --workspace           # 8 ignored: 7 database + 1 live two-agent e2e
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
cargo run -p seedha-line         # line broker and UI on 8080
cargo run -p seedha-caller       # caller agent, debug on 8091
cargo run -p seedha-care         # care agent, debug on 8092
just llama-fast                  # 4B on 11435
just tts                         # Piper on 11500
just system1                     # System 1 detector on 11502
just e2e                         # live two-agent test through the line
# The same gate for another request shape (broadband | cancel | new | billing | status | visit):
#   $env:E2E_SCENARIO="cancel"; cargo test -p seedha-e2e --test two_agent_e2e -- --ignored --nocapture
# Drive an already-running Docker stack:
#   $env:E2E_EXTERNAL="1"; cargo test -p seedha-e2e --test two_agent_e2e -- --ignored --nocapture
python tools/independence_smoke.py
python tools/detection/eval.py --json-out .audit/detection/eval.json
python tools/detection/hillclimb.py
python tools/realism_eval.py --state <state.json> --hold-evidence <holds.json>
```

## Documents

- [Architecture and implementation plan](docs/plans/2026-11-27_182951-seedha-architecture.md)
- [Navigation design, the single turn](docs/design/navigation.md)
- [Agentic loop, the call](docs/design/agentic-loop.md)
- [Demo showcase](docs/demo/showcase.md)
- [Why llama.cpp rather than Ollama](docs/adr/0004-local-llama-cpp.md)
- [Handover context](context.md)
- [System 1 detector](tools/system1/README.md)
- [Detection hill-climb](tools/detection/README.md)

## Stack

- Rust 1.98, axum, tokio, reqwest
- `seedha-line`, `seedha-caller`, `seedha-care`, `seedha-line-protocol`
- `seedha-core` for the state machine, the human detector, and the domain
  library used by the line and the production workers
- Silero VAD 6.3 (MIT) and YAMNet (Apache-2.0) in the System 1 sidecar
- llama.cpp with `qwen3.5-4b` Q4_K_M
- Piper on the CPU path; TADA-3B-ML (Llama 3.2 licence) cloning the Indic Parler
  reference voices on the GPU path
- Postgres 16 for the API and worker path; the line demo keeps its events in
  memory
