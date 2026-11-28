# Seedha

Seedha is a paid voice routing service for India. You tell it the company and the problem. It finds the right department, calls several entry points in parallel, navigates the IVR, waits through hold music, and bridges you to a human who can actually fix it.

The promise is not that the queue disappears. It is that you never sit in it, and you never get bounced to the wrong desk.

## Status

The offline recorded demo runs end to end with a local llama.cpp model, and falls back to a scripted, tool-free model when llama.cpp is not running. 267 tests pass without a database or a model; 8 are ignored by default: seven Postgres integration tests and the live model test. Clippy with `-D warnings` and `cargo fmt --all -- --check` are clean.

- `seedha-core` has 184 passing tests across routing, menu parsing, the turn classifier, the leg state machine, the human detector, the call belief, the plan, the guard, the fast path, the ask registry, the brief, outcome extraction, consent, department verification, and the deterministic support tools.
- `seedha-adapters` and `seedha-worker` have 40 passing tests across the telephony and speech contracts, the Twilio and Sarvam adapters, the leg runner, the supervisor, the event writer, and the trace replay. The replay reports 3 legs, 2 humans, first human at 90 s, one transfer, and zero wrong departments.
- `seedha-api` has 12 passing tests. Nine are route integration tests: consent gating, request creation, the live request view, SSE resume, cancel, and graph list and update.
- The live view is one offline HTML page served by the API. It has the request form with consent, the plan, three leg cards fed by SSE, the human panel that changes from verification pending to verified, the brief, the outcome card, the event log, and the graph admin.
- The API flow verifies the department in a real exchange, bridges the user only after confirmation, plays the brief, and captures the complaint id and promise date. A wrong department gets one transfer, then an escalation.
- The core agent is pure. It owns the belief and returns a decision, a question, or done. The async model call stays in the worker.
- `seedha-demo` has 31 passing tests. The model client speaks the OpenAI-compatible API, constrains the menu digit with a JSON schema, and checks it against the menu. Its two live agents use native OpenAI function calls, and its live end-to-end test runs the same two independent tool-using histories against the fast 4B. The demo serves four fixed clips from `GET /audio/{file}` and generated replies from `GET /audio/generated/{file}`, with flat `.wav` checks on both. The view opens on a request intake, shows the request in a strip, draws the IVR keypad with the current menu digits, and keeps the full call plus the IVR path in a transcript drawer.
- The technical leg has four fixed Piper clips: the disclosure, the root IVR, the technical IVR, and the hold. Priya and the prober are both generated locally with `qwen3.5-4b` on `127.0.0.1:11435` and spoken with Orpheus 3B, `tara` for Priya and `dan` for the prober, with Piper as the fallback. Each side keeps its own message history: its own lines as `assistant`, the other side's lines as `user`, and its own tool calls and tool results. Neither prompt receives the transcript or the other side's instructions. The care agent never sees the intake request. The prober's prompt carries it, and the prober opens by asking whether it is speaking with an AI or a human, states the customer's issue with the request's own duration words, then chases the resolution or a human. The call is not staged. The prober calls `lookup_customer` before its opening and `check_complaint` after Priya gives the ID. Priya calls `lookup_account` and `run_line_test` after the mobile, then `create_complaint`, `book_visit`, and `issue_credit` after the caller agrees to the visit. A tool-using turn allows up to three tool rounds; the fixed complaint ID, visit date, and credit come from the tool results, not the prompts. The transcript drawer shows a compact line per call, such as `PRIYA TOOL lookup_account → Ravi Kumar, active`. The final default run produced 7 generated lines and 7 tool calls with no guard fallback. `clean_request` flattens whitespace and replaces angle brackets with spaces as input cleanup. That is not prompt-injection protection, and the request only drives this fixed broadband scenario.
- Generated replies use Orpheus 3B through a local sidecar on `127.0.0.1:11500` (`tools/orpheus_tts_server.py`, started with `just tts`). Each reply is a 24 kHz mono int16 WAV written to `%TEMP%\seedha-tts\reply-<uuid>.wav` and served from `/audio/generated/<file>`. Orpheus performs expression tags such as `<sigh>` and `<chuckle>` as sound; the transcript and caption strip them. Priya maps to `tara` and the prober to `dan`. The model is `isaiahbjork/orpheus-3b-0.1-ft-Q4_K_M-GGUF`, Apache-2.0, with the `orpheus-cpp` wrapper under MIT, and the SNAC decoder is `onnx-community/snac_24khz-ONNX`. The measured 6.57 s line took 13.75 s in the first test and 12.4 s on a repeat. In the live run, seven lines of 5.9 s to 15.5 s audio took 22 s to 48 s each, so the call is slower than the Piper build. If the sidecar is down, returns a non-200, or returns an invalid WAV, the demo uses Piper; if Piper also fails, the page falls back to browser speech synthesis.
- Both agents are guarded. The guards reject OTPs, human claims, invented or premature complaint IDs, and carrier actions or promises by the prober. A rejected turn speaks a safe fallback and is labelled `guard`. The final Priya line carries the tool results. The normal run has zero `guard` badges.
- Orpheus and Piper speak long digit runs digit by digit through `spoken_form`, so `98123 45678` and `AIRTEL-4821` are read as separate digits while dates and times stay natural. Expression tags survive `spoken_form` and are removed from the visible text. The transcript keeps the normal form.
- The fast path fires on 38 of the 50 menu fixtures and never picks the wrong digit. The full model-backed eval lands with the worker.
- The Orpheus build was verified on the RTX 4080 Super with `qwen3.5-4b` on 11435 and the sidecar on 11500. The final default run took 237 s at 1280x800, against 90 s for the earlier Piper build. It produced 9 spoken turns: 2 recorded and 7 generated, all 7 from Orpheus with 5.9 s to 15.5 s of audio per line, zero `guard` badges, 7 tool calls, and 18 drawer turns including the IVR prompts and 7 tool lines. Priya's first line began with `<sigh>`, and her final line and the prober's close each began with `<chuckle>`. The demo log holds those raw lines, every `Speech` event and the drawer carry the stripped text, and all 7 generated WAVs are 24 kHz mono int16. The prober opened with "Am I speaking with an AI or a human?" and the three-day outage, Priya disclosed she is an AI, the line test found a fault, the prober agreed to the visit and asked for the complaint ID and credit, and Priya gave `AIRTEL-4821`, 29 November 2026, 10:00-12:00, and `CR-3DAY-4821` from the tools. The prober verified the complaint with `check_complaint`. The outcome was `AIRTEL-4821`, 29 November 2026, 10:00-12:00, 30 Nov 11 am, zero wait, zero transfers. The earlier Piper build also ran a five-day request in 91 s and reached the same resolution. The result card is a simulated demo outcome, not an observed carrier result. The run JSON is `orpheus-demo.json` in the local session temp folder, `C:\Users\vikk\AppData\Local\Temp\opencode` on this PC. This evidence file is a local session artifact. It is not committed to the PR or the repository.
- With `ORPHEUS_TTS_URL` pointed at a dead port, the same call fell back to Piper for all 7 generated lines. It took 93 s, produced 7 WAVs at 16 kHz, zero `guard` badges, the same 7 tool calls and outcome, and no console error or overflow. Qwen3-ASR transcribes the Piper line cleanly, so the fallback does not read the tag names. `piper-fallback-demo.json` holds the run.
- Chromium via Playwright at 1280x800 and 390x667 ran the full call with the intake, keypad, drawer, and result. The keypad showed the current menu digits and pressed 2 at the root and technical menus, then hid at hold. The active orb pulsed on the first clip, Priya lit at `human`, the status reached VERIFIED, BRIDGED, and CALL ENDED, the result card showed `AIRTEL-4821` and 29 November 2026, and there was no horizontal overflow or console error. The 390x667 intake and result views also had no horizontal overflow. In Chromium, the drawer is modal. The background is inert, Tab and Shift+Tab stay inside, Escape closes it, and focus returns to Transcript. This is a Chromium check, not a cross-browser audit. Screenshots: `orpheus-demo-intake-1280.png`, `orpheus-demo-ivr-root-1280.png`, `orpheus-demo-ivr-technical-1280.png`, `orpheus-demo-tools-stage-1280.png`, `orpheus-demo-stage-1280.png`, `orpheus-demo-result-1280.png`, `orpheus-demo-drawer-1280.png`, `orpheus-demo-intake-390.png`, `orpheus-demo-result-390x667.png`, and the `piper-fallback-demo-*` set in the local session temp folder. These screenshot files are local session artifacts, not committed to the PR or the repository.
- If llama.cpp is down, the badge shows `scripted (no tools)` and both agents use canned replies. The model-down run produced 13 turns, 11 scripted, zero tool calls, zero `guard` badges, and `AIRTEL-4821` in 99 s; `tool-demo-offline.json` holds the run. If Orpheus is down, the same line is synthesized with Piper with the tags stripped. If Piper is also missing or fails, the page speaks the generated text through the browser's local speech synthesis. The earlier build's Piper-down path produced 10 drawer turns, 6 generated lines with no audio URL, zero `guard` badges, and `AIRTEL-4821`. These evidence files are local session artifacts in the session temp folder, not committed to the PR.

## Run the offline demo

### One-time: llama.cpp and a model

Download the current llama.cpp Windows CUDA build from <https://github.com/ggml-org/llama.cpp/releases> and unpack it, including the matching `cudart` zip. This build was verified with `b12814` and CUDA 12.4:

```powershell
# llama.cpp binaries
C:\Users\vikk\llama.cpp\b12814\llama-server.exe

# models
C:\Users\vikk\models\Qwen3.5-4B-Q4_K_M.gguf
C:\Users\vikk\models\Qwen3.5-9B-Q4_K_M.gguf
```

Start the server on port 11435:

```powershell
C:\Users\vikk\llama.cpp\b12814\llama-server.exe `
  --model C:\Users\vikk\models\Qwen3.5-4B-Q4_K_M.gguf `
  --host 127.0.0.1 --port 11435 `
  -c 8192 -ngl 99 -np 1 -fa on `
  --alias qwen3.5-4b --jinja `
  --chat-template-kwargs '{\"enable_thinking\":false}'
```

`just llama-fast` does the same thing, and it is what the demo and the live test use. `just llama-9b` starts the larger model on 11434 as an optional swap. Point the demo at it with `LLAMA_BASE_URL=http://127.0.0.1:11434`. Both models fit in 16 GB.

### Live two-agent test

The recorded demo and the live end-to-end test share the fast 4B on port 11435. Start it once:

```powershell
just llama-fast   # 4B on 127.0.0.1:11435, alias qwen3.5-4b, 8192 context
just e2e
```

`just e2e` runs `cargo test -p seedha-demo --test two_agent_e2e -- --ignored --nocapture`. The test is ignored by default, so `cargo test --workspace` does not need a model. It runs two independent message histories: the prober, an AI assistant calling Airtel support for a customer, and Priya, an Airtel AI support agent. Each side sees its own previous lines as `assistant` and the other side's lines as `user`. Neither side is scripted and there is no fallback. If the model is down, the test fails.

The test gives each side native OpenAI function tools from `seedha-core`. The prober looks up the customer before its opening line and verifies the complaint after Priya gives the ID. Priya looks up the account, runs a line test, creates the complaint, books the visit, and issues the credit. A tool-using turn allows up to three tool rounds, and the final reply must be spoken text. The prober is offered the verifier only after the complaint ID appears, so it cannot invent one. The test asserts that the prober opens by asking whether it is speaking with an AI or a human and states the issue, that Priya discloses she is an AI assistant, that Priya calls all five support tools and the prober calls both lookups, and that Priya's last line carries `AIRTEL-4821`, 29 November, and `CR-3DAY-4821`. It fails if Priya gives the complaint ID before the prober agrees to the visit, if she claims to be human, if the prober never successfully verifies the complaint and credit, or if the call runs past eight prober turns. On start it reads `/v1/models` and rejects a missing alias, the 9B, and any inkling or looped-transformer name (`inkling`, `loop`, `looped`, `ouro`, `huginn`, `rwkv`).

### One-time: Orpheus 3B voice

The generated lines are spoken by Orpheus 3B through a small FastAPI sidecar. It needs a Python 3.11 venv with `orpheus-cpp` and a matching `llama-cpp-python` wheel. This machine uses a CUDA wheel and the llama.cpp CUDA runtime DLLs:

```powershell
# venv
C:\Users\vikk\AppData\Local\Temp\orpheus-venv\Scripts\python.exe

# CUDA runtime DLLs loaded by llama-cpp-python
$env:LLAMA_CPP_DLL_DIR = "C:\Users\vikk\llama.cpp\b12814"

# packages, using uv against that venv
uv pip install --python C:\Users\vikk\AppData\Local\Temp\orpheus-venv\Scripts\python.exe `
  -r tools\orpheus-requirements.txt
uv pip install --python C:\Users\vikk\AppData\Local\Temp\orpheus-venv\Scripts\python.exe `
  llama-cpp-python --extra-index-url https://abetlen.github.io/llama-cpp-python/whl/cu124

# sidecar on 127.0.0.1:11500
just tts
```

The sidecar loads the model on startup, about 4 s when the GGUF is cached, and `GET /health` answers `{"status":"loading"}` until then. `POST /tts` takes `{"text": "...", "voice": "tara"}` and returns a 24 kHz mono int16 WAV; an empty text or an unknown voice returns 400. The voices are `tara`, `leah`, `jess`, `leo`, `dan`, `mia`, `zac`, and `zoe`. The demo uses `tara` for Priya and `dan` for the prober, and keeps the `spoken_form` digit spelling. The text may carry `<sigh>`, `<chuckle>`, `<laugh>`, `<gasp>`, `<cough>`, `<sniffle>`, `<groan>`, and `<yawn>`; Orpheus performs them as sound, and the transcript strips them.

`ORPHEUS_MODEL_LANG` defaults to `en`, `ORPHEUS_GPU_LAYERS` to `99`, and `ORPHEUS_PORT` to `11500`. `ORPHEUS_PYTHON` overrides the venv for `just tts`, and `LLAMA_CPP_DLL_DIR` overrides the DLL directory. Point the demo at another sidecar with `ORPHEUS_TTS_URL`; the default is `http://127.0.0.1:11500`. The base model `canopylabs/orpheus-3b-0.1-ft` is gated on Hugging Face, and this machine's account already has access. The GGUF quant and the SNAC decoder download without a gate, so the first run needs the network only for those files.

Orpheus is a 3B model, so synthesis is slower than Piper. A 6.57 s line took 13.75 s in the first test and 12.4 s on a repeat on the RTX 4080 Super, and the sidecar serializes synthesis. In the live call, seven lines of 5.9 s to 15.5 s audio took 22 s to 48 s each, and the call finished in 237 s. The demo starts preparing each line while the previous one plays.

### Start the app

```powershell
cargo run -p seedha-demo
```

Open <http://localhost:8080>. The page opens on the request intake with a sample Airtel broadband prompt. Edit it or keep it, then press **Connect the agent**. The IVR, hold, and disclosure are recorded. Priya and the caller are both generated through the local model and spoken with Orpheus 3B. The request strip keeps the prompt visible, and the IVR keypad shows the digits the technical leg presses. No live call is placed; the retention and care legs are visual only.

Piper is the fallback and still needs its files:

```powershell
# defaults
$env:PIPER_EXE = "C:\Users\vikk\piper\piper\piper.exe"
$env:PIPER_VOICE = "C:\Users\vikk\piper\voices\en_US-danny-low.onnx"          # caller
$env:PIPER_VOICE_KATHLEEN = "C:\Users\vikk\piper\voices\en_US-kathleen-low.onnx" # Priya
```

Orpheus writes `reply-<uuid>.wav` to the system temp directory under `seedha-tts`, and the demo serves it from `/audio/generated/<file>`. If the sidecar is down or returns an error or an invalid WAV, the demo synthesizes the same line with Piper. If Piper is missing or fails too, the server omits the audio URL and the page speaks the text with the browser's local speech synthesis. The demo never fails because a voice is missing.

If llama.cpp is not running, the app prints `llama.cpp not reachable ... using the scripted model` and the UI badge shows `scripted (no tools)`.

### Container path

```powershell
podman machine set --memory 8192
podman machine start
podman compose -f deploy/podman-compose.yml up --build -d
```

The container reaches the native llama.cpp server at `host.containers.internal:11435`. If that alias does not resolve, set `LLAMA_BASE_URL` to the Windows LAN IP in `deploy/.env`.

## Model choice

The strategist only chooses one digit from a closed set. The prompt already lists the valid digits and their labels. That makes a small model enough, and the measurements agree.

| Model | Size | Measured p50 | Measured p95 | When to use it |
|---|---|---|---|---|
| `Qwen3.5-4B` Q4_K_M | 2.7 GB | 738 ms | 814 ms | Default. Fastest, fits with room for 8K context. |
| `Qwen3.5-9B` Q4_K_M | 5.7 GB | 1046 ms | 1468 ms | Stronger on ambiguous or code-mixed menus. |
| `gemma-4-12b` Q4_K_M | 7.1 GB | not measured | not measured | Fallback if Qwen underperforms on the Hindi fixtures. |

All figures come from this machine, 20 requests per model, 8K context, the same JSON schema and prompt. The fixture set was 10 menus, two runs each. The 9B scored 18/20, the 4B scored 20/20. That sample is too small to claim a quality difference, but it is enough to pick the 4B as the default and keep the 9B as a one-flag swap.

Why not a larger model. The 26B to 35B MoE models need 16 GB to 22 GB for the weights before any context. They spill to CPU on this card and miss the latency budget. The 14B to 24B dense models add latency without adding much on a closed-set digit choice.

The model cannot invent a digit. The JSON schema puts the current menu digits in an `enum`, so the sampler cannot emit anything else. The Rust guard checks the digit against the parsed menu as a second boundary.

## Offline

Once llama.cpp, the GGUF, Orpheus, and Piper are on disk, the demo needs no network. There is no Ollama, no Twilio, no Sarvam, and no cloud model in the path. The technical leg plays four fixed local WAVs served by the demo binary. Priya and the caller are generated by llama.cpp and synthesized locally with Orpheus 3B, with Piper as the fallback. `spoken_form` reads long digit runs one digit at a time, so the mobile and complaint ID are digit-by-digit while dates and times stay natural. The fixed menu lines were transcribed with `Qwen3-ASR-0.6B` on llama.cpp; `assets/audio/asr.json` holds that output. No live call is placed.

To prove it, disconnect the network and run the demo again. The page, the call, the model, and the audio all still work.

## Database

Postgres 16 is part of the full stack. The schema, the Airtel seed graph, and the store live in `migrations/` and `crates/seedha-adapters/src/store/`. The offline demo still keeps its events in memory.

```powershell
# one time: copy deploy/.env.example to deploy/.env and set POSTGRES_PASSWORD
just db        # start Postgres 16 on localhost:5433
just migrate   # apply migrations/0001, 0002, and 0003
just test-db   # seven Postgres integration tests
```

`just test-db` uses `TEST_DATABASE_URL`, then `DATABASE_URL`, then `postgres://seedha:seedha@localhost:5433/seedha`. Use `localhost`, not `127.0.0.1`; Podman's Windows port forward does not answer on the IPv4 loopback. For a direct run:

```powershell
$env:DATABASE_URL = "postgres://seedha:seedha@localhost:5433/seedha"
cargo test -p seedha-adapters --test store_ranking -- --ignored
```

The database has seven tables plus `_sqlx_migrations`. The seed inserts Airtel and five broadband outage entry points across the front line, nodal, and appellate levels. Ranking reads the p50 wait from observations in the last 30 days where a human was reached, and falls back to `expected_wait_s` when there are none. Migration 0003 stores the consent grant, the recording flag, and the grant time on the request.

The Twilio and Sarvam adapters are behind transport traits with fakes and recorded cassettes. The tests never touch the network, and no live call or cloud transcription is placed. The Twilio adapter maps the opaque graph channel to an E.164 number through its config; a live run needs that map filled.

## Run the API

The API is the Postgres path. It owns the store, the supervisor, the event bus, and the live runtime in one process.

```powershell
$env:DATABASE_URL = "postgres://seedha:seedha@localhost:5433/seedha"
$env:TELEPHONY = "mock"
$env:MOCK_SPEED = "20"
cargo run -p seedha-api
```

Open <http://localhost:8080>. The form creates a request, the page opens the SSE stream, and the graph tab lists and edits the entry points. The mock trace is pinned to the three seeded front-line channels. The SSE stream supports `Last-Event-ID`, so a refresh keeps the plan and the event log.

The API emits `human_detected`, then `verified` only after the department reply is classified. The live view shows the verified department, the brief, the bridge, and the outcome. A wrong department gets one transfer, then an escalation.

## What the demo shows

1. The page opens on the request intake. The sample prompt is an Airtel broadband outage, three days down. Connect the agent, and the request strip keeps the prompt visible for the call.
2. Three entry points opened in parallel. Retention, broadband technical, general care.
3. The technical leg plays four fixed clips: the disclosure, the root IVR, the technical IVR, and the hold. Priya and the prober are both generated turn by turn against `qwen3.5-4b`, with the Orpheus `tara` and `dan` voices.
4. The IVR keypad shows the current menu digits and presses 2 at the root and technical menus while the recorded IVR plays, then hides when the call reaches hold.
5. The root menu goes to the local strategist. The technical menu is a fast-path hit. Every chosen digit is checked against the parsed menu.
6. The two-agent conversation is turn-based. Each side keeps its own message history: its own lines as `assistant`, the other side's lines as `user`, and its own tool calls and tool results. The prober's prompt carries the intake request. The care agent never sees the request. No stage or next-move instruction is passed, so each side decides what to say from the conversation. The prober calls `lookup_customer` before its opening, speaks first, asks whether it is speaking with an AI or a human, and states the outage with the request's own duration words. Priya calls `lookup_account` and `run_line_test` after the mobile, then `create_complaint`, `book_visit`, and `issue_credit` after the caller agrees. The drawer shows one compact tool line per call.
7. Both sides are guarded. The guards reject OTPs, human claims, invented complaint IDs, a complaint ID before the visit is agreed, and carrier actions or promises by the prober. A rejected turn uses a safe fallback and shows `guard` in the transcript.
8. Priya discloses she is an AI, takes the mobile, asks about the restart, offers the visit, and only after the prober agrees creates the complaint, books the visit, and issues the credit. Her final line carries `AIRTEL-4821`, the 29 November 2026 visit, and `CR-3DAY-4821` from the tool results. The prober verifies the complaint with `check_complaint`. If Priya only offers a human transfer, the result card shows a human handoff. The result card is a simulated demo outcome built from the tool results and her final line, not an observed carrier result.
9. The orb stage shows the active speaker's amplitude, the IVR pill during IVR and hold, Priya lighting up at `human`, the arc flowing at `bridged`, and the result card at `OUTCOME`.

The demo footer says "Recorded IVR and hold. Generated care agent and assistant. No live call is placed." The fixed audio is our own Piper test line, not a real Airtel call. The two conversation agents are generated at runtime and spoken with Orpheus 3B, with Piper as the fallback; only the model-down fallback is canned.

## Documents

- [Architecture and implementation plan](docs/plans/2026-11-27_182951-seedha-architecture.md)
- [Navigation design, the single turn](docs/design/navigation.md)
- [Agentic loop, the call](docs/design/agentic-loop.md)
- [Demo showcase](docs/demo/showcase.md)
- [Why llama.cpp rather than Ollama](docs/adr/0004-local-llama-cpp.md)
- [Handover context](context.md)

## Stack

- Rust 1.98, axum, tokio, reqwest
- llama.cpp with an OpenAI-compatible server and a GGUF model
- Qwen3.5 4B or 9B, Q4_K_M
- Podman Compose and a Containerfile
- Piper with Danny and Kathleen voices for the fixed clips, and Orpheus 3B with `tara` and `dan` for both generated agents, with Piper as the fallback, served locally by the demo binary
- Postgres 16 backs the persistence layer, including the schema, the Airtel seed, and the store. The offline demo still keeps its events in memory.

## Why it is structured this way

- The call lifecycle is pure and I/O-free, so every recorded call is a replayable test.
- The agent is two layers. A reflex parses one menu and picks a digit. A strategist keeps a belief, a plan, and a budget, and decides when to press, wait, go back, ask the user, or escalate.
- The model chooses only among digits that exist in the parsed menu, and a pure guard rejects anything outside it.
- The assistant's conversation is model-generated from the intake request and native tool results. A guard rejects OTPs, human claims, invented complaint IDs, premature complaint IDs, and carrier actions, and the safe fallback is spoken if a reply fails.
- Priya is a second model agent with her own policy and her own history. She never sees the intake request. The prober carries the request. Neither side sees the other's instructions, and no stage move is supplied. Both use the shared tools from `seedha-core`, and a stateless guard keeps both sides safe without constraining the order of the conversation.
- Telephony and speech are traits with mock implementations, so the demo never depends on a live network.
- The routing graph is a database table, not a hardcoded tree, because menus rot.

## Commands

```bash
cargo test --workspace          # 267 tests, 8 ignored: 7 database, 1 live model
cargo run -p seedha-demo        # two-agent orb demo on http://localhost:8080
cargo run -p seedha-worker      # routing preview
just db                         # Postgres 16 on localhost:5433
just migrate                    # apply the schema and the Airtel seed
just test-db                    # the seven Postgres integration tests
just llama-fast                 # start the fast 4B on 11435 for the demo and the e2e test
just llama-9b                   # start the 9B on 11434 as an optional swap
just tts                        # start the Orpheus 3B TTS sidecar on 11500
just e2e                        # live two-agent test against the fast 4B
podman compose -f deploy/podman-compose.yml up --build -d
podman compose -f deploy/podman-compose.yml down
```

## Next step

Implement the rest of the architecture plan as stacked phase PRs. The offline scope is fixed. Telephony and speech are mock adapters with contract tests, not live paid integrations. The live view stays a single offline HTML page. The fixed IVR audio is Piper-generated and served locally; its menu lines were transcribed with `Qwen3-ASR-0.6B` on llama.cpp. Both conversation agents are generated at runtime, guarded, and spoken locally. The audio is not copied from a carrier, and no live call is placed.
