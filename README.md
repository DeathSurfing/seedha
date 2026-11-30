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

The request is the input to a typed call plan, not an intake string. The line
asks the local Qwen model for a small JSON draft (company, service, intent,
route), validates it in `seedha-core/src/scenario.rs`, and builds the plan: the
desired outcome, the IVR route, the winning department, the ordered cast of care
roles, their tools and facts, the holds, and the outcome keys. The model is the
System 1 reflex layer; the agents are the System 2 talkers. No cloud model is in
the path.

The model's intent is the fast decision. The router covers broadband outage,
slow broadband, cancellation, new connection, new-connection status, plan
change, billing dispute, duplicate bill, complaint status, engineer visit, DTH
no signal, mobile no signal, slow mobile data, mobile port, address change, app
login, and a generic care plan. The company is
a plan field: a Jio, Vi, ACT, Tata Play, or other request is answered in that
company's name and departments, not as Airtel. A request that names no service
or outcome gets the generic care plan, which opens a specialist case and gives
the case reference and callback; it never silently becomes the broadband outage.
The deterministic scorer is the fallback when the model is unreachable, and the
started event says which source was used. The model's intent is accepted only
when the request supports it: an upgrade the model calls a new connection is
built as a plan change, and a request the model cannot support falls back to the
request-supported plan.

The line sends the caller a `CallerBrief` with the customer's request, the
customer's own facts, the desired outcome, and FNV-1a hashes of the references
the caller may verify. It carries no care flow order, no expected statuses, no
care names or departments, no plaintext reference, and no plan-authored opening
line. The caller states the customer's request from the request and the facts.
The line sends the care process a `RoleBrief` per leg with the persona, task,
tools, facts, and transfer target. The caller learns each agent's name and
department from the greeting, and AI versus human from the line's
`TurnContext.connected` and the greeting.

The line serves the UI and the line API on `8080`. The caller and care debug
endpoints are on `8091` and `8092` with separate tokens on the host path. The
Docker stack does not publish those two ports; the independence smoke skips
their token checks unless `SEEDHA_AGENT_DEBUG=1` and the agents run on the host.
The System 1 detector is on `11502`, llama.cpp is on `11435`, and the TTS sidecar
is on `11500`. The agents are started with only the line URL; no agent URL
appears in the other's config.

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

### Far-end denoising (adapter path)

The production adapter path cleans inbound far-end audio before transcription
and turn classification. `ActiveLeg::on_media` runs `Denoiser::process` first:
8 kHz mono PCM16 is resampled to 48 kHz, cleaned with `nnnoiseless` (a BSD-3
RNNoise port), and resampled back. Mu-law is decoded to PCM; a valid 8 kHz mono
PCM16 WAV is parsed and rebuilt. RNNoise's VAD replaces the chunk's speech level
with the 90th-percentile frame probability, gated below 0.5 to 0; music is
preserved. Text, other rates, other channel counts, and the 4-byte fake RIFF
pass through unchanged, so the demo and replay fixtures keep their hand-authored
levels.

On the 23.9 s `crates/seedha-adapters/tests/fixtures/ivr-root-8k.wav` with
deterministic white noise at 5 dB SNR, the quiet-frame noise floor fell 13.07 dB
and speech RMS fell 0.75 dB. A noisy 2 s speech chunk scored 0.998 on the VAD;
quiet and loud noise-only chunks both scored 0.0. The demo plays one-way audio
and has no inbound PCM, so this stage does not change the demo. The live Twilio
media path and the 20 ms chunker are not built; the denoiser expects
utterance-sized chunks and does not carry FIR state across frames.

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

The line plays the caller disclosure, then walks the plan's IVR route. The
model chooses the intent; the plan derives the route for that intent and
validates it against the menu. The digit is the validated plan route, not a
separate model choice. For the broadband outage that is the root menu, press
**5** (broadband and internet) after the VAD speech end plus the 900 ms IVR gap,
then the technical menu, press **2** the same way. A cancellation presses **2**
then **1** into the retention menu. A plan change presses **2** then **2** into
the plan-change menu. A new connection presses **1** then **1** into the sales
menu. A billing dispute presses **3** then **1**. A complaint status check
presses **7** then **1**. DTH no signal presses **6**; an address change presses
**8**. The retention and care menus remain visual losing legs.

The recorded root and technical menus are used where they fit. A non-Airtel
company needs a root menu that names that company, so the line synthesizes the
root prompt with the local TTS sidecar and speaks it through the same detector.
The other recorded menus do not name a company and are reused.

The initial queue hold plays the recorded hold message and music for its
natural 11 s. Each transfer hold plays the same `hold.wav` from 05:00, after the
spoken hold message, so the detector hears the music bed. The broadband plan
declares 30 s and 90 s; the demo default `DEMO_HOLD_SCALE=0.1` plays 3 s and
9 s, and `DEMO_HOLD_SCALE=1.0` plays the real waits. The single-leg plans have
no transfer hold. The detector confirms the music in about 1.2 s; the `HOLD`
state then runs for the scaled wait. The browser hold and the far-end tap
include the confirmation lead-in
before the pill starts. The result card reports the plan's declared wait and
transfer count.

The care cast comes from the plan. The broadband plan casts Neha (front office,
AI), Priya (broadband technical, AI), and Suresh (billing and retention,
human). The cancellation plan casts Suresh (retention, human). The plan-change
plan casts Suresh (plan changes, human). The new-connection plan casts Neha (new
connections, AI). The billing-dispute plan casts Suresh (billing, human). The
complaint-status plan casts Priya (complaint desk, AI). The engineer-visit plan
casts Priya (broadband technical, AI). The generic care plan casts Neha
(customer care, AI), who opens a specialist case. A human role is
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
- **C, barge-in:** the caller interrupts the care role and the care role
  interrupts the caller. The plan supplies a short interjection for each
  direction; the line synthesizes it in the current role's voice, streams it
  through the detector, and cuts the other side only after the detector confirms
  speech. The line records the interrupt, waits 500 ms of silence, and the
  interrupted agent answers from its model. The care interjection asks for the
  registered mobile, a fact the caller already knows, so the caller never has
  to invent a reference to answer it. The call continues; the barge is a
  capability, not a call-ending control. Both directions are wired for every
  plan, not only the broadband plan, and the interjections are `barge` line
  audio, not agent dialogue.

The evidence is in `state-control-a*`, `state-control-b*`, and
`.audit/model-hillclimb/runs/e2e-barge-both-2.json`.

### Historical live runs

These browser captures are from 2026-11-29, before the request-driven build.
They remain the visual and real-hold reference for the UI; the current live
evidence is the e2e matrix below. The original clean 1280x800 broadband call
took 346.2 s (5:46) with real holds; the 390x667 call took 332.1 s (5:32). Both
reached `AIRTEL-4821`, 29 November 2026, 10:00-12:00, `CR-3DAY-4821`, 2
transfers, and 120 s. The pill held `HOLD 0:30` and `HOLD 1:30` for 30.33 s and
89.95 s at 1280, and 30.25 s and 90.12 s at 390. The detector timeline shows
30 000 ms and 90 000 ms HOLD state intervals. Both runs have the 11 s initial
queue hold (11.09 s and 11.08 s). There are 5 caller
and 9 far-end speech records and zero overlaps in each run. The realism eval
scored the 1280 transcript 94/100 and the 390 transcript 96/100. There were
zero console errors and no horizontal overflow.

The clean capture set is `state-clean-1280-*.png` and `state-clean-390-*.png`
(intake, ivr, hold1, hold2, priya, suresh, result, drawer), with the state,
status, and timeline JSON beside it. The set lives outside the repository in
`%TEMP%\opencode` on this machine; it is not part of the checkout. `hold1` and
`hold2` show `HOLD 0:15` and
`HOLD 0:45` at real hold scale 1.0. The result card sits above the caption;
when the outcome opens the card, the caption is hidden and the card does not
intersect its box. The label is `VISIT`. The UI diagnostic ran the same page at
0.05 hold scale in a fresh browser: both orb canvases had live WebGL2 contexts
and `data-webgl="true"` at load, at Priya, and at Suresh; the result caption was
hidden with no card intersection. The broken gray orbs were the capture
harness's `--use-gl=swiftshader` flag; the page now also falls back to the CSS
orb core if a context is lost. The historical 390 real-hold evidence is
preserved as `state-390-prev-toolhash.json` and
`state-390-timeline-prev-toolhash.json`; the smoke now reads the current
Docker `/api/evidence` instead.

### Verification

- `cargo test --workspace` passes. The core has 189 unit tests; the line 21; the
  caller 18; the care 30; the protocol 4; the e2e 6 independence tests and two
  gate tests (the amount scanner and the distinct-first-answer check), plus the
  ignored live call. There are 8 ignored tests: seven Postgres and the live
  two-agent e2e.
- `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --all
  -- --check` are clean.
- The live e2e ran on the final code. The CPU path used Piper and no barge. The
  GPU path used TADA-3B and qwen3-4b, with the GPU override's
  `LINE_BARGE_IN=1`. Each row passed the full gate: the plan id, the model
  source, the company, the labelled outcome and reference, the detail, the
  follow-up, the extra credit reference, the verified reference checks, the care
  tool result, the transfer count, the declared wait, the DTMF digits, the care
  cast, the first care greeting and first substantive answer, the initial hold,
  the closed line log, the interrupts and 500 ms barge turns, zero near/far
  speech overlaps, every speech source, and every spoken amount.

  | Scenario | Stack | Holds | Route | Outcome | Wall |
  |---|---|---|---|---|---|
  | `cancel_broadband` (subscription) | GPU, TADA-3B | initial | 2, 1 | `CANCELLATION` / `CANCEL-7788` | 123.0 s |
  | `broadband_outage` (wifi fault) | GPU, TADA-3B | 30 s | 5, 2 | `COMPLAINT` / `AIRTEL-4821` + visit | 191.6 s |
  | `slow_speed` (wifi slow) | GPU, TADA-3B | initial | 5, 8 | `SPEED FIX` / `SPEED-5140` | 137.0 s |
  | `mobile_no_signal` | GPU, TADA-3B | initial | 5, 1 | `NETWORK FIX` / `AIRTEL-NET-6221` | 132.0 s |
  | `mobile_data_slow` | GPU, TADA-3B | initial | 5, 1 | `DATA FIX` / `AIRTEL-DATA-5140` | 147.0 s |
  | `new_connection` | GPU, TADA-3B | initial | 1, 1 | `ORDER` / `ORDER-5521` | 185.4 s |
  | `billing_dispute` | GPU, TADA-3B | initial | 3, 1 | `CREDIT` / `CREDIT-9911` | 119.4 s |
  | `complaint_status` | GPU, TADA-3B | initial | 7, 1 | `STATUS` / `CMP-3391` | 108.9 s |
  | `engineer_visit` | GPU, TADA-3B | initial | 5, 2 | `VISIT` / `VISIT-2210` | 149.1 s |
  | `dth_no_signal` | GPU, TADA-3B | initial | 6 | `COMPLAINT` / `AIRTEL-6221` | 152.1 s |
  | `address_change` | GPU, TADA-3B | initial | 8 | `ADDRESS` / `ADDR-3310` | 104.8 s |
  | `plan_change` | GPU, TADA-3B | initial | 2, 2 | `PLAN CHANGE` / `CHANGE-6642` | 126.9 s |
  | `generic_support` | GPU, TADA-3B | initial | 2 | `CASE` / `CASE-9000` | 121.4 s |
  | `broadband_outage` (Airtel, two runs) | GPU, TADA-3B | 30 + 90 s, 1.0 | 5, 2 | `COMPLAINT` / `AIRTEL-4821` + `CR-3DAY-4821` | 344.5 / 359.8 s |
  | `broadband_outage` (Jio) | GPU, TADA-3B | 30 + 90 s, 1.0 | 5, 2 | `COMPLAINT` / `JIO-4821` + `CR-3DAY-4821` | 360.0 s |
  | `broadband_outage` | GPU, TADA-3B | 30 + 90 s, 0.05 | 5, 2 | `COMPLAINT` / `AIRTEL-4821` + `CR-3DAY-4821` | 253.3 s |
  | `cancel_broadband` | CPU, Piper | initial | 2, 1 | `CANCELLATION` / `CANCEL-7788` | 176.6 s |
  | `cancel_broadband` | GPU, TADA-3B | initial | 2, 1 | `CANCELLATION` / `CANCEL-7788` | 114.9 s |

  The credit rows recorded 2 transfers, 120 s of declared holds, 2 interrupts
  (one per direction), and 2 Barge turns with `gap_ms: 500`; the 1.0 row ran
  twice and both runs verified `[complaint, credit]`. The wifi-fault row
  recorded 1 transfer, 30 s, no unasked credit, and the e2e now requires
  `run_line_test` in the row's tool list. The two mobile rows recorded 0
  transfers and their own checks (`network`, `data`); mobile no-signal is
  `NETWORK FIX` / `AIRTEL-NET-6221` and mobile slow is `DATA FIX` /
  `AIRTEL-DATA-5140`, with no DTH, Wi-Fi, or broadband tool in either row. The
  0.05 run is the fast repeatable gate; the 1.0 runs are the real-hold evidence.
  The 1.0 times vary per live run: this round measured 344.5 s and 359.8 s, the
  round-4 verifier measured 352.84 s and 351.82 s, and the earlier PR values
  369.4 s and 337.2 s did not reproduce. The generic row is the unseen request:
  `CASE` / `CASE-9000`, no loop. The plan-change row is the upgrade:
  `PLAN CHANGE` / `CHANGE-6642`, not an order. The full 18-row matrix log and
  its per-row JSON are in `.audit/round4-2026-11-30/matrix-18.md` and
  `matrix-18.json` (ignored by git); the evidence files are in
  `%TEMP%\opencode` under the `verify5-` prefix.
- `python tools/independence_smoke.py` passes against the live Docker stack.
  It reads the current `/api/evidence`, not a stale capture, and checks the
  model source, the company, the transfer/wait consistency, the follow-up, the
  paired credit verification, the outcome reference, the line-log schema, zero
  overlaps, no guard or scripted speech, the auth boundary, and the Rust
  independence tests.
- `tools/detection/eval.py` last measured 44/44 segments, turn F1 1.000,
  0 false-early, 0 overlaps, hold start p95 1200 ms, hold end p95 785 ms. The
  detector code is unchanged since `f2df6d7`; this round did not rerun the eval.
  Every live e2e row below used the live System 1 sidecar.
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
call plan through the local System 1 model. The sample is the broadband outage;
try `cancel my wifi`, `Cancel my subscription from airtel`, `My wifi isn't
working please help`, `My wifi is slow please fix`, `My mobile has no signal`,
`My mobile internet is slow`, `new broadband connection`,
`upgrade my broadband plan`, `billing dispute about an extra charge`, `what is
the status of my complaint`, `book an engineer`, `my DTH has no signal`, `change
my address`, `my Jio broadband is down`, or an unseen request such as `my
corporate VPN keeps disconnecting`. The three sample requests are three plans:
the subscription is a retention cancellation (`CANCELLATION`), the
not-working wifi is a broadband fault with a line test, a complaint, and a
visit (`COMPLAINT`), and the slow wifi is a speed test and a speed fix
(`SPEED FIX`). A mobile signal fault is a mobile network fix (`NETWORK FIX`) and
slow mobile data is a mobile data fix (`DATA FIX`); neither becomes a DTH or a
Wi-Fi plan. The plan declares 30 s and 90 s holds; the demo default
`DEMO_HOLD_SCALE=0.1` plays 3 s and 9 s, so a full broadband call is about
2 to 3 minutes. Set `DEMO_HOLD_SCALE=1.0` for the real 5:30 holds. The
single-leg plans are shorter. The UI shows the route in the
keypad, the cast as each role joins, and the labelled outcome with the extra
credit reference and the follow-up in the result card. The started event
carries the chosen plan, the company, the model the planner used, and the model
source for the observer and the evidence.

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
the two-interruption barge demo by default for every plan; `LINE_BARGE_IN=0`
disables it.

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
- `tts` on 11500: Piper on the CPU path; TADA-3B-ML cloning the Parler references
  on the GPU override.
- `model-init` and `llm`: the lazy GGUF download and the local llama.cpp server
  on 11435.

The agents wait for the model to be healthy before they connect, so the first
call uses the real model. Every agent dialogue line in the verified rows is
model-generated; the live e2e fails on any `guard` or `scripted` speech source.
The line's own disclosure is the one recorded line, and the two barge
interjections are line-injected plan audio, labelled `barge` in the evidence.
The model calls lookup, line test, complaint, visit, credit, plan change, case,
and transfer as tools; when the 4B speaks one of those actions without a tool
call, the line executes the action from the spoken line, so the model still
drives the call. Guard rejections are retried with a correction note that names
the rejected fact. If the retries still fail, the caller makes a constrained
model repair; a remaining scripted fallback is a safety net and a gate failure,
not the verified path. A tool that returns a reference must also return every
key the outcome needs, and the generic plan's case tool returns the status and
next step it closes on.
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

# Chatterbox TTS on 11500 (the Docker CPU path uses Piper)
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

The plan declares 30 s and 90 s holds; the demo default `DEMO_HOLD_SCALE=0.1`
plays 3 s and 9 s, so a full broadband call is about 2 to 3 minutes. Set
`DEMO_HOLD_SCALE=1.0` for the real 5:30 holds. The dev-only
`DEMO_HOLD_SCALE=0` and `DEMO_NO_AUDIO=1` bypass the detector; the line logs
that. `DEMO_DETECTOR=off` (or `LINE_DETECTOR=off`) is for unit tests only. A
live run logs that the detector was on. `LINE_HOLD_SILENT=1` and
`LINE_SUPPRESS_GREETING=1` are the two silent-path controls. `LINE_BARGE_IN=1`
runs the two-interruption barge call; the line records both interrupts and
grants each interrupted agent a turn after 500 ms of silence.

### The live two-agent e2e

```powershell
cargo build -p seedha-line -p seedha-caller -p seedha-care
$env:E2E_SCENARIO = "cancel"   # broadband | cancel | subscription | wifi_fault | wifi_slow | new | billing | status | visit | dth | address | upgrade | generic | jio
cargo test -p seedha-e2e --test two_agent_e2e -- --ignored --nocapture
```

It starts the line on `18080` and the two agents on `18091`/`18092`, drives the
line's observer API, and asserts the plan id, the model source, the company, the
labelled outcome and reference, the detail, the follow-up, the extra credit
reference, the verified reference checks, the care tool results, the transfer
count, the declared wait, the DTMF digits, the care cast, the first care
greeting and the first substantive care answer, the closed line log, the holds,
the barge interrupts and 500 ms turns, and zero speech overlaps. It also fails
on any `guard` or `scripted` speech source, requires every agent line to be
model generated, and rejects a spoken rupee amount or plan speed that no tool
result or the request contains, including `Rs`, `INR`, and a spelled amount. It uses the real line protocol; it never calls into an
agent. To drive an already-running stack instead, set `E2E_EXTERNAL=1` (default
`http://127.0.0.1:8080`, `dev-observer-token`); `E2E_LINE` and `E2E_OBSERVER`
override them. Set `E2E_BARGE=1` when the stack runs with `LINE_BARGE_IN=1`,
and `E2E_TIMEOUT_S` for a real-hold run (the default is 900 s).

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
- The Rust independence rows pass in `cargo test --workspace`. The Python smoke
  `python tools/independence_smoke.py` reads the current Docker stack's
  `/api/evidence`, or a capture passed with `--evidence`; it does not read the
  old `state-390.json`. It checks the model source, the company, the
  transfer/wait consistency, the follow-up, the verified references, the
  line-log schema, zero overlaps, no guard or scripted speech, the auth
  boundary, and the Rust independence tests. The host-only 8091/8092
  token checks run only with `SEEDHA_AGENT_DEBUG=1`, because the Docker stack
  keeps those ports private.
- The care debug endpoint refuses the caller's token and the caller's endpoint
  refuses the care token. The observer API refuses an agent token.
- Each agent's established connections go only to the line and its own
  model/TTS; there is no agent-to-agent port.
- An unknown line event is rejected by the protocol and the line.
- The broadband call completes with 2 transfers, 2 minutes, and no overlap.

The live caller verifies the exact token it heard against the plan's FNV-1a
hash. A one-character slip does not verify. The one-edit correction exists only
on a model `check_reference` tool call; the live caller makes that check
deterministically and is not offered the tool, so the correction is not on the
verified path. A reference the far end never said is rejected.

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
- The 0.05 hold scale is the fast repeatable gate; the 1.0 runs are the real
  30/90 s hold evidence. The clean 1280/390 captures use real hold scale 1.0;
  the orb diagnostic uses 0.05 and is labeled as such.
- The Layla reference is the user's instruction in
  `C:\Users\vikk\.local\share\opencode\opencode.db`, session
  `ses_de2c24207ffeqTIkTbv83u1cwb`: "the decisions should be done via the system
  1 model like Layla". No Layla model or design exists in the model list or this
  repository. The intended fast-decision layer is therefore the local Qwen
  planner in `seedha-line/src/planner.rs` plus the validated schema in
  `seedha-core/src/scenario.rs`. The deterministic scorer remains as the safety
  fallback, and the started event names the source.
- The model chooses the intent and the company; the builder validates the intent
  against the request and derives the route for that intent. A model intent the
  request does not support falls back to the request-supported plan; an upgrade
  the model calls a new connection is built as a plan change. The generic care
  plan opens a specialist case with a case reference, not an invented complaint
  ID. Adding a new intent means adding a builder arm and, when needed, a care
  tool.
- Both guards reject a spoken amount or plan speed that is not in the request,
  the plan facts, or a tool result. The markers are `₹`, `Rs`, `INR`, `amount`,
  Mbps, and Gbps; a spelled amount ("one thousand three hundred rupees") is
  rejected too. A four-digit invented rupee figure is caught even though it is
  shorter than the six-digit reference scan. The caller guard also rejects an
  identity claim ("I'm Ravi Kumar") and a possessive for the customer's
  service or address ("my broadband", "my address").
- The care cast is selected from the plan, not generated at runtime. The role
  prompt is generated from the `RoleBrief`.
- The caller verifies a reference it actually heard with a deterministic
  `check_reference` call; the spoken dialogue is still generated by the caller
  model. The caller's model has only the lookup tool, so it cannot leak a tool
  name into a line.
- The plan's credit handoff has a line-level safety net: if the technical model
  has finished the outcome tools and the caller asked for the credit but the
  model did not issue the transfer, the line executes the plan's credit transfer.
  Only outcome tools gate that transfer; a skipped account lookup or line test
  does not. The transfer is held until the caller verifies the complaint
  reference. The care role completes a missing reference tool before it closes
  or announces a transfer, then speaks the result from its model. The role still
  talks; the plan owns the action.
- The front office has the same plan handoff: after the caller's first
  substantive turn, if the model did not call its transfer and the next leg is
  not the credit leg, the line transfers to technical. The technical leg then
  runs the line test, the complaint, and the visit.
- The barge is plan-driven and detector-timed for every plan. The line
  synthesizes the interjection in the current role's voice, waits for the
  detector's speech frames, cuts the other side, and grants the interrupted
  agent a 500 ms turn. The interjection is plan audio, labelled `barge`; the
  interrupted agent's answer is model-generated.
- The account lookup uses the registered mobile from the role's known facts
  instead of a second mobile challenge; the tool still rejects any other phone.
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
  The live e2e fails any `guard` or `scripted` speech line.
- `tools/model_hillclimb.py` still scores the broadband beats; the
  multi-scenario gate is the live e2e.
- A line-only `docker compose up -d line` still leaves the caller and care on
  the old line session. Recreate the three services together:
  `docker compose up -d --force-recreate line caller care`. The default
  one-command compose starts all three together.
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
# The same gate for another request shape (broadband | cancel | subscription | wifi_fault | wifi_slow | mobile_signal | mobile_slow | new | billing | status | visit | dth | address | upgrade | generic | jio):
#   $env:E2E_SCENARIO="cancel"; cargo test -p seedha-e2e --test two_agent_e2e -- --ignored --nocapture
# Drive an already-running Docker stack, and include the barge assertions:
#   $env:E2E_EXTERNAL="1"; $env:E2E_BARGE="1"; $env:E2E_TIMEOUT_S="900"
#   cargo test -p seedha-e2e --test two_agent_e2e -- --ignored --nocapture
python tools/independence_smoke.py   # reads the current Docker /api/evidence
python tools/independence_smoke.py --evidence <timeline.json>
python tools/detection/eval.py --json-out .audit/detection/eval.json
python tools/detection/hillclimb.py
python tools/realism_eval.py --state <state.json> --hold-evidence <holds.json>
```

## Documents

- [Pitch deck](deck/seedha-pitch.pdf) ([HTML source](deck/seedha-deck.html), [renderer](deck/render.py))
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
