# Seedha

Seedha is a paid voice routing service for India. You tell it the company and the problem. It finds the right department, calls several entry points in parallel, navigates the IVR, waits through hold music, and bridges you to a human who can actually fix it.

The promise is not that the queue disappears. It is that you never sit in it, and you never get bounced to the wrong desk.

## Status

The offline recorded demo runs end to end with a local llama.cpp model, and falls back to a scripted model when llama.cpp is not running. 240 tests pass without a database. Seven more Postgres integration tests run against a real database with `just test-db`.

- `seedha-core` has 160 passing tests across routing, menu parsing, the turn classifier, the leg state machine, the human detector, the call belief, the plan, the guard, the fast path, the ask registry, the brief, outcome extraction, consent, and department verification.
- `seedha-adapters` and `seedha-worker` have 40 passing tests across the telephony and speech contracts, the Twilio and Sarvam adapters, the leg runner, the supervisor, the event writer, and the trace replay. The replay reports 3 legs, 2 humans, first human at 90 s, one transfer, and zero wrong departments.
- `seedha-api` has 12 passing tests. Nine are route integration tests: consent gating, request creation, the live request view, SSE resume, cancel, and graph list and update.
- The live view is one offline HTML page served by the API. It has the request form with consent, the plan, three leg cards fed by SSE, the human panel that changes from verification pending to verified, the brief, the outcome card, the event log, and the graph admin.
- The API flow verifies the department in a real exchange, bridges the user only after confirmation, plays the brief, and captures the complaint id and promise date. A wrong department gets one transfer, then an escalation.
- The core agent is pure. It owns the belief and returns a decision, a question, or done. The async model call stays in the worker.
- `seedha-demo` has 27 passing tests. The model client speaks the OpenAI-compatible API, constrains the menu digit with a JSON schema, and checks it against the menu. It also runs a two-agent care conversation, one model call per turn. The demo serves four fixed clips from `GET /audio/{file}` and generated replies from `GET /audio/generated/{file}`, with flat `.wav` checks on both.
- The technical leg has four fixed Piper clips: the disclosure, the root IVR, the technical IVR, and the hold. Priya and the caller are both generated locally with `qwen3.5-9b` and spoken with Piper, Kathleen for Priya and Danny for the caller. Each call sees only its own last line and the other side's last line; neither prompt receives the transcript or the other side's instructions. Priya's policy is a short ordered rule table, not hidden orchestrator state. The first run under that policy produced 11 conversation turns with all 11 from the model and no guard fallback.
- Both agents are turn-guarded. The caller guard rejects invented numbers, OTPs, promises, carrier actions, department repeats, and complaint IDs before Priya gives one. The care guard rejects early complaint IDs or dates, OTP requests, refunds, claims that the caller is human, invented complaint IDs, and off-sequence turns. A rejected turn speaks the safe fallback and is labelled `guard`.
- Piper speaks long digit runs digit by digit through `spoken_form`, so `98123 45678` and `AIRTEL-4821` are read as separate digits while dates and times stay natural. The transcript keeps the normal form.
- The fast path fires on 38 of the 50 menu fixtures and never picks the wrong digit. The full model-backed eval lands with the worker.
- The two-agent demo was verified on the RTX 4080 Super with `qwen3.5-9b`: 56 events and 11 generated conversation turns, all from `llama.cpp:qwen3.5-9b` at 0.4 s to 0.7 s, with no guard fallback. Priya opened, confirmed the department, took the mobile, the issue, and the restart answer, offered the visit, and gave `AIRTEL-4821` and 29 November only after the caller agreed. The outcome was `AIRTEL-4821`, 29 Nov 6 pm, 30 Nov 11 am, zero wait, zero transfers.
- The orb stage was checked in Chromium at 1280x800 and 390px wide. The active orb peaked at analyser level 0.52 on the first clip, Priya lit at `human`, the status reached BRIDGED and CALL ENDED, the result card appeared, and there was no horizontal overflow or console error.
- If llama.cpp is down, the badge shows `scripted` and both agents use canned replies. If Piper is missing or fails, the page speaks the generated text through the browser's local speech synthesis.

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

Start the server on port 11434:

```powershell
C:\Users\vikk\llama.cpp\b12814\llama-server.exe `
  --model C:\Users\vikk\models\Qwen3.5-4B-Q4_K_M.gguf `
  --host 127.0.0.1 --port 11434 `
  -c 4096 -ngl 99 -np 1 -fa on `
  --alias qwen3.5-4b --jinja `
  --chat-template-kwargs '{\"enable_thinking\":false}'
```

`just llama` does the same thing. `just llama-9b` starts the larger model. The 9B is slower but stronger on ambiguous Hinglish menus. Both fit in 16 GB.

### Start the app

```powershell
cargo run -p seedha-demo
```

Open <http://localhost:8080> and press **Start**. The IVR, hold, and disclosure are recorded. Priya and the caller are both generated through the local model and spoken with Piper. No live call is placed; the retention and care legs are visual only.

The generated conversation needs Piper:

```powershell
# defaults
$env:PIPER_EXE = "C:\Users\vikk\piper\piper\piper.exe"
$env:PIPER_VOICE = "C:\Users\vikk\piper\voices\en_US-danny-low.onnx"          # caller
$env:PIPER_VOICE_KATHLEEN = "C:\Users\vikk\piper\voices\en_US-kathleen-low.onnx" # Priya
```

Piper writes `reply-<uuid>.wav` to the system temp directory under `seedha-tts`, and the demo serves it from `/audio/generated/<file>`. If Piper is missing or fails, the server omits the audio URL and the page speaks the text with the browser's local speech synthesis.

If llama.cpp is not running, the app prints `llama.cpp not reachable ... using the scripted model` and the UI badge shows `scripted`.

### Container path

```powershell
podman machine set --memory 8192
podman machine start
podman compose -f deploy/podman-compose.yml up --build -d
```

The container reaches the native llama.cpp server at `host.containers.internal:11434`. If that alias does not resolve, set `LLAMA_BASE_URL` to the Windows LAN IP in `deploy/.env`.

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

Once llama.cpp, the GGUF, and Piper are on disk, the demo needs no network. There is no Ollama, no Twilio, no Sarvam, and no cloud model in the path. The technical leg plays four fixed local WAVs served by the demo binary. Priya and the caller are generated by llama.cpp and synthesized locally with Piper. `spoken_form` reads long digit runs one digit at a time, so the mobile and complaint ID are digit-by-digit while dates and times stay natural. The fixed menu lines were transcribed with `Qwen3-ASR-0.6B` on llama.cpp; `assets/audio/asr.json` holds that output. No live call is placed.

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

1. A request for Airtel broadband, three days down.
2. Three entry points opened in parallel. Retention, broadband technical, general care.
3. The technical leg plays four fixed clips: the disclosure, the root IVR, the technical IVR, and the hold. Priya and the caller are both generated turn by turn, with Kathleen and Danny voices.
4. The root menu goes to the local strategist. The technical menu is a fast-path hit. Every chosen digit is checked against the parsed menu.
5. The two-agent conversation is turn-based. Each call sees only its own last line and the other side's last line; neither sees the transcript. Priya's model gets the caller's line, her own previous line, and an ordered policy table. The caller's model gets Priya's line, its own previous line, and the static caller facts.
6. Both sides are guarded. The caller guard rejects invented numbers, OTPs, promises, carrier actions, department repeats, and premature complaint IDs. The care guard rejects early complaint IDs or dates, OTP requests, refunds, human claims, invented IDs, and off-sequence turns. Rejected turns use the safe fallback and show `guard` in the transcript.
7. Priya confirms the department, takes the mobile, the issue, and the restart answer, offers the visit, and only then gives `AIRTEL-4821` and 29 November. The outcome is built from `extract_outcome` on her final line.
8. The orb stage shows the active speaker's amplitude, the IVR pill during IVR and hold, Priya lighting up at `human`, the arc flowing at `bridged`, and the result card at `OUTCOME`.

The demo footer says "Recorded IVR and hold. Generated care agent and assistant. No live call is placed." The fixed audio is our own Piper test line, not a real Airtel call. The two conversation agents are generated at runtime; only the offline fallback is canned.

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
- Piper with Danny and Kathleen voices for the fixed clips and both generated agents, served locally by the demo binary
- Postgres 16 backs the persistence layer, including the schema, the Airtel seed, and the store. The offline demo still keeps its events in memory.

## Why it is structured this way

- The call lifecycle is pure and I/O-free, so every recorded call is a replayable test.
- The agent is two layers. A reflex parses one menu and picks a digit. A strategist keeps a belief, a plan, and a budget, and decides when to press, wait, go back, ask the user, or escalate.
- The model chooses only among digits that exist in the parsed menu, and a pure guard rejects anything outside it.
- The assistant's conversation is model-generated from a fixed fact set. A guard rejects invented numbers, promises, OTPs, and premature complaint IDs, and the safe fallback is spoken if a reply fails.
- Priya is a second model agent with her own policy. She sees only the caller's last line and her own last line, never the transcript, and a stage-aware guard keeps the care sequence safe and on-policy.
- Telephony and speech are traits with mock implementations, so the demo never depends on a live network.
- The routing graph is a database table, not a hardcoded tree, because menus rot.

## Commands

```bash
cargo test --workspace          # 238 tests, 7 database tests ignored
cargo run -p seedha-demo        # two-agent orb demo on http://localhost:8080
cargo run -p seedha-worker      # routing preview
just db                         # Postgres 16 on localhost:5433
just migrate                    # apply the schema and the Airtel seed
just test-db                    # the seven Postgres integration tests
just llama                      # start llama-server with the 4B model
just llama-9b                   # start llama-server with the 9B model
podman compose -f deploy/podman-compose.yml up --build -d
podman compose -f deploy/podman-compose.yml down
```

## Next step

Implement the rest of the architecture plan as stacked phase PRs. The offline scope is fixed. Telephony and speech are mock adapters with contract tests, not live paid integrations. The live view stays a single offline HTML page. The fixed IVR audio is Piper-generated and served locally; its menu lines were transcribed with `Qwen3-ASR-0.6B` on llama.cpp. Both conversation agents are generated at runtime, guarded, and spoken locally. The audio is not copied from a carrier, and no live call is placed.
