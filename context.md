# Handover context

Last updated: 28 November 2026, from the Windows PC with the RTX 4080 Super. The two-agent orb demo is on `feat/recorded-demo`.

This is the first file to read on the Windows PC. It covers what exists, what does not, how to run the offline demo, and what to build next.

## What Seedha is

A paid voice routing service for India. You tell it the company and the problem. It finds the right department, calls several entry points in parallel, navigates the IVR, waits through hold music, and bridges you to a human who can actually fix it.

The promise is not that the queue disappears. It is that you never sit in it, and you never get bounced to the wrong desk.

The business is per-call routing, not a cut of a refund. Start with Airtel broadband, because the TRAI escalation ladder is public and the pain is universal.

## Current state

### Works

- `seedha-core` has 161 tests across routing, menu parsing, the turn classifier, the leg state machine, the human detector, the call belief, the plan, the guard, the fast path, the ask registry, the brief, outcome extraction, consent, department verification, and the navigation eval.
- `seedha-adapters` and `seedha-worker` have 40 tests across the mock telephony and speech contracts, the Twilio and Sarvam adapters, the leg runner, the supervisor, the event writer, and the replay. The Airtel trace replays to 3 legs, 2 humans, first human at 90 s, one transfer, and zero wrong departments.
- `seedha-demo` has 32 tests, serves the two-agent orb view at `http://localhost:8080`, runs the whole Airtel scenario, and streams events over SSE. It serves four fixed clips from `GET /audio/{file}` and generated replies from `GET /audio/generated/{file}`, with flat `.wav` name checks on both. The view opens on the request intake, shows the request in a strip, draws the IVR keypad with the current menu digits, and keeps the full call plus the IVR path in a transcript drawer.
- The technical leg plays four fixed Piper WAV clips from `assets/audio/`: the disclosure, the root IVR, the technical IVR, and the hold. `clips.json` holds their transcript and durations; the browser plays them through one `<audio>` element. The fixed menu lines were transcribed with `Qwen3-ASR-0.6B` on llama.cpp; `assets/audio/asr.json` holds that output.
- Priya and the caller are both generated at runtime with `qwen3.5-9b`, one call per turn, and synthesized with Piper into `reply-<uuid>.wav`. Priya uses Kathleen, the caller uses Danny. The orchestrator advances a seven-step care stage and gives each side its next move. Each agent sees its own previous line, the other side's last line, and that move. The caller also gets the request and its static facts. Neither prompt receives the transcript or the other side's instructions. The exchange is a staged demo. The orchestrator supplies each side's next move, and both agents generate only the wording. `clean_request` flattens whitespace and replaces angle brackets with spaces as input cleanup, not prompt-injection protection. The request only drives this fixed broadband scenario. The final run produced all 11 conversation turns from the model with no guard fallback.
- The caller guard rejects invented long numbers, promises, OTPs, carrier actions, department repeats, and complaint IDs before Priya gives one. The care guard rejects early complaint IDs or visit dates, OTP requests, refunds, human claims, invented complaint IDs, and off-sequence turns. A rejected turn speaks the safe fallback and the transcript shows `guard`.
- `spoken_form` makes Piper read long digit runs one digit at a time. The phone and complaint ID are digit-by-digit; dates and times stay natural. The transcript keeps the normal form.
- The orb stage uses a Web Audio analyser only while a clip plays. The active orb pulses, the IVR pill pulses during the recorded IVR and hold, Priya lights at `human`, the arc flows at `bridged`, and the result card rises at `outcome`. The page is one offline HTML file with no CDN or React.
- `seedha-api` serves request intake, the live request view, SSE with `Last-Event-ID` resume, and the graph routes. It owns Postgres, the supervisor, the event bus, and the in-memory runtime. It has 9 integration tests and 3 unit tests; the integration tests use a fake store.
- The live view is one offline HTML page served by the API. It has the request form with consent, the plan, three leg cards fed by SSE, the human panel that changes from verification pending to verified, the brief, the outcome card, the event log, and the graph admin. A request deep link survives a refresh.
- The API verifies the department in a real exchange, bridges the user only after confirmation, plays the brief, and captures the complaint id and promise date. A wrong department gets one transfer, then an escalation.
- Postgres has the seven-table schema, the Airtel seed with five broadband outage entry points, a `PostgresStore` that ranks by the observed p50 wait, and the consent fields from migration 0003. Seven integration tests run with `just test-db`.
- The Twilio and Sarvam adapters are behind transport traits with fakes and a recorded Sarvam cassette. The tests never touch the network. The Twilio adapter resolves the opaque graph channel to an E.164 number through its config.
- The two-agent demo was verified end to end on this PC with llama.cpp and `qwen3.5-9b`. A full call takes about 101 s to 104 s. The final acceptance measured 101.3 s at 1280x800 and 100.9 s at 390x844, and the 390x667 result checks took about 101 s. The transcript has 15 turns: four recorded and 11 generated, all from `llama.cpp:qwen3.5-9b` at 0.3 s to 0.8 s, with zero `guard` badges. Priya and the caller alternated, the complaint ID was not given before the visit agreement, and the outcome was AIRTEL-4821, 29 Nov 6 pm, 30 Nov 11 am, zero wait, zero transfers. The result card is a simulated demo outcome, not an observed carrier result. Three wordings of the same broadband request (A, B, and C) each produced 15 turns, 11 generated, zero `guard` badges, and `AIRTEL-4821`. Each opening began with "I'm calling on behalf of a customer". The A and C issue lines used the request's three-day duration and never said "since Tuesday"; B kept "since Tuesday" from its own request. The three runs took 102.1 s, 103.1 s, and 103.7 s. The full transcripts, first lines, issue lines, guard counts, turns, durations, result, and console errors are in `three-prompts.json` in the local session temp folder, `C:\Users\vikk\AppData\Local\Temp\opencode` on this PC. These evidence files are local session artifacts. They are not committed to the PR or the repository. The median gap between generated lines is 0.38 s to 0.39 s, and the range is 0.35 s to 0.43 s across the final runs.
- The orb page was checked in Chromium at 1280x800, 390x844, and 390x667 with no horizontal overflow and no console errors. The keypad showed the current menu digits and pressed 2 at the root and technical menus, then hid at hold. The active orb pulsed on the first clip, Priya lit at `human`, the status reached BRIDGED and CALL ENDED, and the result card showed `AIRTEL-4821`. At 390x667 the orb labels hide when the result card opens, so they do not overlap the card. In Chromium, the drawer is modal. The background is inert, Tab and Shift+Tab stay inside, Escape closes it, and focus returns to Transcript. This is a Chromium check, not a cross-browser audit. Screenshots: `final-intake-1280.png`, `final-ivr-root-1280.png`, `final-ivr-technical-1280.png`, `final-stage-1280.png`, `final-result-1280.png`, `final-drawer-1280.png`, `final-result-390x667.png`, and the matching `-390` files in the local session temp folder. These screenshot files are local session artifacts, not committed to the PR or the repository.
- The model client speaks the OpenAI-compatible API at `/v1/chat/completions`, reads the loaded model from `/v1/models`, constrains the menu digit with a JSON schema, and constrains both conversation replies and Priya's replies to `{"reply": string}`. It falls back to the scripted model when llama.cpp is unreachable.
- llama.cpp build `b12814` (Windows CUDA 12.4) is installed at `C:\Users\vikk\llama.cpp\b12814` and detects the 4080 with 15,061 MiB free.
- The compose file and the `Containerfile` exist and the YAML validates. The compose file no longer has an Ollama service.
- The entire workspace compiles with `cargo check --workspace`. All 245 tests pass, and clippy with `-D warnings` and `cargo fmt --all -- --check` are clean.

### Not done yet

- The compose stack has not been run on this PC. The Podman machine is stopped and has only 2 GB of RAM. Run `podman machine set --memory 8192` before the first `podman compose up`.
- The demo has not been run inside the container against the native llama.cpp server. That is the first container test.
- The fixed IVR is a Piper-generated test line, not Airtel's own prompts. The technical leg has the fixed IVR, hold, and disclosure, plus a fully generated two-agent conversation. Retention and care remain text-only visual legs. The menu lines were transcribed with Qwen3-ASR 0.6B.
- The technical leg runs the real parser, fast path, model, two-agent conversation, TTS, and guards. The retention and care legs are scripted for the showcase.
- The API live view shows the verified department, the brief, the bridge, and the outcome. The ask-user channel is still not wired.
- The offline demo still does not use Postgres. Its events stay in memory. The API is the Postgres path.
- The API does not persist call legs or call events in phase 4A. Live legs and the event history stay in memory; the writer is wired to the runner but not to Postgres.
- The API emits `human_detected`, then `verified` only after the department reply. A wrong department gets one transfer, then an escalation.
- The API still uses the mock telephony and speech adapters. The Twilio and Sarvam adapters are library code with cassettes; the disclosure and dial gate are in the runner. Twilio audio playback needs a public clip URL or Media Streams; the adapter currently plays text clips through `<Say>` and maps the channel to an E.164 number through its config.
- The full agent loop in `seedha-core` is not wired into `seedha-demo`. The demo calls the two model endpoints directly, and its call sequence is fixed even though both agents' turns are generated. The orchestrator supplies each side's next move; neither agent chooses what to do.
- The SSE endpoint replays history only while a call is running. A refresh mid-demo rebuilds the orbs, captions, history, and result from the `started` reset. Audio stays silent until Replay is pressed, because the browser needs a gesture. A refresh after the call ends shows the intake and does not rebuild the last result.

## The one command

The app is one command. The model is a separate, one-time process.

```powershell
# terminal 1, once per boot
just llama

# terminal 2
podman machine set --memory 8192   # one time
podman machine start
podman compose -f deploy/podman-compose.yml up --build -d
```

Open `http://localhost:8080`. The page opens on the request intake with a sample Airtel broadband prompt. Edit it or keep it, then press **Connect the agent**. The technical leg plays the fixed disclosure, IVR, and hold. Priya and the caller are both generated by llama.cpp and spoken with Piper. The request strip keeps the prompt visible, and the IVR keypad shows the digits the technical leg presses. The footer says "Recorded IVR and hold. Generated care agent and assistant. No live call is placed."

If llama.cpp is not running, the app prints `llama.cpp not reachable ... using the scripted model` and the UI badge shows `scripted`. The demo still runs. The final model-down run produced 15 turns, 11 scripted, zero `guard` badges, and `AIRTEL-4821` in 95 s. If Piper is missing or fails, the page speaks the generated text with browser speech synthesis. The final Piper-down run produced 15 turns, 11 spoken by the browser, zero `guard` badges, and `AIRTEL-4821` in 114 s. Screenshots: `final-scripted-1280.png`, `final-scripted-drawer-1280.png`, `final-nopiper-1280.png`, and `final-nopiper-drawer-1280.png` in the local session temp folder. These files are not committed to the PR or the repository.

Stop it with:

```powershell
podman compose -f deploy/podman-compose.yml down
```

## Live two-agent test

The recorded demo still uses `just llama-9b` on port 11434. The live end-to-end test uses the fast 4B on port 11435, so both can run at once.

```powershell
just llama-fast   # 4B on 127.0.0.1:11435, alias qwen3.5-4b, 8192 context
just e2e
```

`just e2e` runs `cargo test -p seedha-demo --test two_agent_e2e -- --ignored --nocapture`. The test is ignored by default, so `cargo test --workspace` needs no model. It keeps two independent message histories: the prober is an AI assistant calling Airtel support for a customer, and Priya is an Airtel AI support agent. Each side sees its own previous lines as `assistant` and the other side's lines as `user`. Neither side is scripted and there is no fallback. A missing model fails the test.

It asserts that the prober opens by asking whether it is speaking with an AI or a human, that Priya asks for the registered mobile and the prober gives it, that Priya discloses she is an AI assistant, and that Priya either gives `AIRTEL-4821` or offers a human transfer. It fails when Priya gives the complaint ID before the prober agrees to the visit, when she claims to be human, or when the call runs past eight prober turns. On start it reads `/v1/models` and rejects a missing alias, the 9B, and any inkling or looped-transformer name: `inkling`, `loop`, `looped`, `ouro`, `huginn`, `rwkv`. It passed on five consecutive runs on 28 November 2026, each with three prober turns. A missing alias fails before the call starts with the available model names in the message.

## Database

The persistence layer is Postgres 16. The compose file runs it with a `pgdata` volume, a `pg_isready` healthcheck, and host port 5433. Copy `deploy/.env.example` to `deploy/.env` and set `POSTGRES_PASSWORD` before `just up`.

```powershell
just db        # start only the postgres service
just migrate   # apply migrations/0001_init.sql and 0002_seed_airtel.sql
just test-db   # the seven ignored store integration tests
```

`just test-db` sets `DATABASE_URL` from `TEST_DATABASE_URL`, then `DATABASE_URL`, then `postgres://seedha:seedha@localhost:5433/seedha`. Use `localhost`; Podman's Windows port forward does not answer on `127.0.0.1`. The tests use `#[sqlx::test]`, so each one gets an isolated database and the migrations run first. The default `cargo test --workspace` does not touch the database; it reports the seven store tests as ignored.

The seed inserts Airtel and five `broadband_outage` entry points:

| Channel | Department | Level | Expected wait |
|---|---|---|---|
| `airtel:retention` | retention | front line | 180 s |
| `airtel:bb-tech` | broadband technical | front line | 420 s |
| `airtel:care` | general care | front line | 900 s |
| `airtel:nodal-bb` | broadband nodal | nodal | 300 s |
| `airtel:appellate-bb` | broadband appellate | appellate | 120 s |

Ranking is the plan's query. It takes the p50 wait from observations in the last 30 days where a human was reached, falls back to `expected_wait_s`, filters by company, issue, level, active, and IST hour, then orders ascending and limits to five. The store returns the p50 in `EntryPoint.expected_wait_s`, so callers see the observed truth rather than the hand-entered prior.

## Windows PC setup with the 4080 Super

The reliable path is native llama.cpp on Windows. Podman on Windows runs inside a WSL2 VM. Passing an NVIDIA GPU into a container needs the Windows driver, the CUDA WSL driver, and the NVIDIA Container Toolkit inside the Podman machine. Native llama.cpp uses the 4080 directly, and the container reaches it over the host alias.

### One-time

1. Download the Windows CUDA build of llama.cpp from <https://github.com/ggml-org/llama.cpp/releases>. This machine uses `llama-b12814-bin-win-cuda-12.4-x64.zip` plus `cudart-llama-bin-win-cuda-12.4-x64.zip`, unpacked to `C:\Users\vikk\llama.cpp\b12814`.
2. Confirm the GPU is visible:
   ```powershell
   C:\Users\vikk\llama.cpp\b12814\llama-server.exe --list-devices
   ```
3. Download the model:
   ```powershell
   C:\Users\vikk\llama.cpp\b12814\llama-server.exe --hf-repo unsloth/Qwen3.5-4B-GGUF --hf-file Qwen3.5-4B-Q4_K_M.gguf
   ```
   Or place `Qwen3.5-4B-Q4_K_M.gguf` in `C:\Users\vikk\models`.
4. Start the server:
   ```powershell
   just llama
   ```
5. Confirm the API answers:
   ```powershell
   curl http://localhost:11434/v1/models
   ```
6. Start the app, open `http://localhost:8080`. The badge should show `qwen3.5-4b`.

### Why this model

`Qwen3.5-4B-Q4_K_M` is 2.7 GB. It leaves room on a 16 GB card for 8K context and the compute buffers, and it answered short strategist turns in 544 ms and 819 ms in an earlier two-turn run. `Qwen3.5-9B-Q4_K_M` is 5.7 GB and answered in 1046 ms and 1468 ms. Use the 9B only if the Hinglish fixture set shows a quality gap. `just llama-9b` starts it.

Do not use a 26B to 35B MoE at Q4 on this card. The weights alone are 16 GB to 22 GB and the model spills to CPU. The same applies to a 24B dense model.

If the model badge shows `scripted`, the app cannot reach llama.cpp. Check these in order:

1. `llama-server` is running on port 11434.
2. `curl http://localhost:11434/v1/models` works on Windows.
3. `curl http://host.containers.internal:11434/v1/models` works from inside the app container.
4. If the host alias fails, set `LLAMA_BASE_URL` to the Windows LAN IP, for example `http://192.168.1.20:11434`, and allow port 11434 through the Windows firewall.

## Offline checklist

The demo must run with the network disconnected.

- [ ] The llama.cpp binaries are present locally.
- [ ] The GGUF is present locally: `C:\Users\vikk\models\Qwen3.5-4B-Q4_K_M.gguf`.
- [ ] The server stays up: `just llama`.
- [ ] The page loads from `localhost`, no CDN.
- [ ] The fixed WAVs are present under `assets/audio/`.
- [ ] Piper is present at `C:\Users\vikk\piper\piper\piper.exe`, with Danny at `C:\Users\vikk\piper\voices\en_US-danny-low.onnx` and Kathleen at `C:\Users\vikk\piper\voices\en_US-kathleen-low.onnx`.
- [ ] The demo completes with the network cable pulled.
- [ ] The fallback scripted model works if llama.cpp is stopped.

The fixed clips are served by the demo binary from `assets/audio/`. Both conversation agents are synthesized locally by Piper, Priya with Kathleen and the caller with Danny, and served from `/audio/generated/`. `spoken_form` reads long digit runs one digit at a time. If Piper is missing or fails, the page speaks the text with browser speech synthesis. The first clip starts on the Connect click, which gives the browser its playback gesture. A refresh mid-demo replays state silently until Replay is pressed. No live call is placed.

## What to build next

The agreed scope is the full architecture plan, delivered as stacked phase PRs, with the offline promise kept.

1. **Phase 0 and 1 are done.** The core has the leg state machine, the turn classifier, the strategist prompt and schema, the ask-user channel, the fast path, the navigation eval, and the consent gate.
2. **Phase 2 is done.** Postgres has the schema migrations, the Airtel seed data, and the `PostgresStore`. Ranking uses observations when they exist and falls back to `expected_wait_s` when they do not.
3. **Phase 3 is done.** The mock telephony and speech adapters, the leg runner, the supervisor, the event writer, and the replay harness are in `seedha-adapters` and `seedha-worker`.
4. **Phase 4 is done.** The API has request creation, the live request view, SSE with resume, cancellation, the graph routes, and the one-process `ROLE=all` wiring. The live view is one offline HTML page with the request form, the plan, the leg cards, the human panel, and the graph admin.
5. **Phase 5 is done.** The Twilio and Sarvam adapters are behind transport traits with fakes and a recorded cassette. Consent is persisted in migration 0003. No live calls or cloud transcriptions are placed.
6. **Phase 6A is done.** The runner verifies the department, plays the disclosure, bridges the user, plays the brief, and captures the outcome. The live view shows verified, brief, bridged, and outcome. Phase 6B is the ask-user channel.
7. **Phase 7.** Add the metrics, the eval report, and the rate limits.
8. **Phase 8, local only.** Add the Caddy container if it is useful locally. Do not deploy to a public domain. The technical-leg IVR WAVs are generated. Record the fallback video.

Do not add GitHub Actions. The repo is private, the user chose local gates, and `just test`, `just clippy`, and `just fmt` are the checks.

## Key decisions and why

**llama.cpp, not Ollama.** Ollama was not installed and adds a model lifecycle the demo does not need. llama.cpp exposes the same GGUF weights through an OpenAI-compatible server and lets us constrain output with a JSON schema. See `docs/adr/0004-local-llama-cpp.md`.

**The 4B model is the default.** It is faster and, on the 10-menu fixture set, no worse than the 9B. The 9B is a one-flag swap for hard menus.

**One binary for the demo.** `seedha-demo` runs the API, the state, and the fixed call sequence in one process. Fewer moving parts, one container, easier offline. The production split into API and worker is still in the plan.

**The shared trace is pinned to the seeded channels.** The API renames the trace legs to `airtel:retention`, `airtel:bb-tech`, and `airtel:care` before dialing. Without the pin, `MockTelephony` hands out trace legs in dial order and the first task to dial decides the winner. With the pin, the broadband technical leg reaches the human at 90 s and the other two are cancelled.

**The model is constrained twice.** The menu parser returns a closed set of digits. The JSON schema puts that set in an `enum`, so the sampler cannot emit anything else. The guard rejects anything outside the set again. This prevents the worst failure, a press into a random department.

**The scripted model is a first-class fallback.** The demo must never fail because the model is not ready. The scripted model produces the same shape of decision, so the UI and the guard do not change.

**Native llama.cpp on Windows.** GPU passthrough into Podman on Windows is possible but fragile. Native llama.cpp uses the 4080 directly and the container reaches it over the host alias. One command for the app, one-time setup for the model.

**No cloud.** No Twilio, no Sarvam, no hosted LLM. The offline promise is real, and it is also the best demo insurance. Venue wifi cannot break it. The real adapters are built behind traits with cassettes, not called live.

**The fixed test IVR is ours.** The technical leg uses four WAVs generated with Piper: the disclosure, the root IVR, the technical IVR, and the hold. The fixed transcript comes from `clips.json`, and the menu lines were transcribed with `Qwen3-ASR-0.6B` on llama.cpp. The footer says "Recorded IVR and hold. Generated care agent and assistant. No live call is placed." It never claims a real Airtel call.

**Both conversation agents are generated, not recorded.** The demo runs a turn-based loop with a caller model and a care model. The orchestrator advances a seven-step care stage and gives each side its next move. Each agent sees its own previous line, the other side's last line, and that move. The caller also gets the request and its static facts. Neither sees the transcript or the other side's instructions. Both replies are constrained to `{"reply": string}`, guarded, and spoken with Piper. Rejected turns speak the safe fallback and show `guard`. A stage-aware care guard keeps the sequence on policy when the 9B repeats a question.

**Long numbers are spelled for speech.** `spoken_form` splits digit runs of four or more, so the mobile and complaint ID are digit-by-digit. Dates, times, and short numbers stay natural. The transcript keeps the normal form.

## Known risks

- **llama.cpp reachability from the container.** `host.containers.internal` may not resolve on the Podman Windows machine. The fallback is the Windows LAN IP and a firewall rule. Test this before touching the demo narrative.
- **Podman machine memory.** The default machine has 2 GB. Postgres and a Rust build will struggle. Set it to 8 GB before the first compose run.
- **First build time.** The Rust build inside Podman is slow. Use `--build` once, then reuse the image.
- **Model latency.** The 4B answers a short structured prompt in about 0.5 s to 0.8 s on this card. The 9B is about 1.0 s to 1.5 s. The demo's `Thinking` event covers the wait.
- **Model quality on Hinglish.** Qwen3.5 is strong on Hindi and English. The eval fixture set is the real test. If it fails, switch to the 9B or Gemma 4 12B.
- **Port conflicts.** 8080 and 11434 must be free.
- **Audio playback.** It needs a user gesture. The Start button provides it; Replay re-arms it after a refresh. The fixed clips and generated WAVs are local, so no network is involved.
- **Generated reply quality.** The 9B sometimes repeats the mobile or department question. The caller prompt opens in the first person and both prompts push direct answers, the care stage guard keeps the sequence on policy, and off-script or unsafe text is replaced with the safe fallback labelled `guard`.
- **The scenario is scripted.** The demo is a showcase, not a general IVR navigator. The fixed voice is a synthetic test IVR, not a carrier recording. Both conversation agents are generated, but the orchestrator supplies each side's next move and the call sequence is fixed. The result card is a simulated demo outcome, not an observed carrier result. The request cleanup replaces angle brackets with spaces before the model sees the text, as input cleanup rather than prompt-injection protection. Say all of these plainly if a judge asks.

## Open questions

1. Does the 4B hold above 90% action accuracy on the full 50-menu fixture set, or does the 9B earn its extra latency?
2. Does `host.containers.internal` resolve from the Podman container on this machine?
3. Do we want a real Airtel call in the demo, or is the offline simulated call enough for the first round?
4. Should the first real integration be Twilio or Exotel, given Indian termination rates?
5. How much of the routing graph is public data and how much is observed?

## Repo map

```text
seedha/
  context.md                      this file
  README.md                       quick start
  Cargo.toml                      workspace
  justfile                        llama, db, migrate, test, test-db, fmt, clippy, compose
  migrations/
    0001_init.sql                 seven tables and the indexes
    0002_seed_airtel.sql          Airtel and five broadband outage entry points
    0003_consent.sql              consent grant, recording flag, and grant time
  crates/
    seedha-core/                  domain, routing, menu, leg machine, agent (161 tests)
    seedha-adapters/              telephony, speech, Twilio, Sarvam, store, mocks, PostgresStore (29 tests, 7 DB tests)
    seedha-api/                   request API, SSE, graph routes, runtime, live view (12 tests)
    seedha-worker/                leg runner, supervisor, writer, replay, migrate (11 tests)
    seedha-demo/                  the two-agent orb demo (32 tests)
      src/main.rs                 axum server, SSE, fixed and generated audio routes, orb page test
      src/state.rs                in-memory event bus
      src/events.rs               the event schema
      src/model.rs                llama.cpp client, caller and care conversations, scripted fallback
      src/script.rs               the fixed call sequence, two-agent loop, guards, stage policy
      src/tts.rs                  Piper synthesis, voice selection, spoken_form, WAV duration parsing
      src/ui.html                 the request intake, two-orb stage, IVR keypad, and transcript drawer
  assets/
    audio/                        four fixed Piper clips and the generated-reply route
      clips.json                  four fixed clip ids, files, speakers, text, durations
      asr.json                    the Qwen3-ASR 0.6B transcript used for the check
      *.wav                       four fixed clips
  deploy/
    podman-compose.yml            app and Postgres, native llama.cpp on the host
    Containerfile                 multi-stage Rust build
    .env.example                  llama.cpp, Postgres, and DATABASE_URL
  docs/
    plans/                        architecture and implementation plan
    design/                       navigation and agentic loop
    demo/                         showcase script and mock
    adr/                          local llama.cpp decision
```

## Git history

```text
fd50bb8 docs: record the first-person openings and the local evidence folder
70d7568 fix: open the call in the first person and take the duration from the request
584d495 docs: describe the 390x667 timing as about 101 s
35f778f docs: state the demo limits and evidence
8eb3a68 fix: label the demo outcome and trap drawer focus
ad095b1 docs: record the final demo evidence
ad526c8 fix: polish the demo intake, keypad, and drawer
42bf80b fix: keep the running call visible and hidden panels unfocusable
c1e1357 fix: prepare the next voice turn while the current line plays
5cdae97 fix: open the call as a short first-person request
67c5815 chore: remove demo slop
563583f fix: drive both agents from the request and their call stage
e1adb1a feat: stage the request intake, call strip, and IVR keypad
cc42a33 docs: record the all-model two-agent run
02060b9 feat: make the bridge arc and history strip legible
335faed fix: keep each agent on its own last line
2e16981 fix: extract a complaint id after a raised complaint
9f5f8f9 docs: record the two-agent stage
8132f79 feat: add the two-orb call stage
f93a302 feat: run the conversation turn by turn
e26b065 feat: add the care agent conversation
1e8f273 docs: record the generated conversation
294f427 feat: generate and speak the care replies
9ad76d4 feat: add the assistant conversation model
54cee06 fix: use the qwen3-asr transcript and label the losing legs
3c40bee docs: record the recorded demo
b6df8d4 feat: play the recorded call in the demo view
```

The branch sits on `feat/verification` at `7c5078a`. The history block is current to `fd50bb8`. The stack merges #1 through #9.

## The demo script, in one paragraph

Open the page. Press Start and connect the sample request, or edit it first. Two orbs float on a dark stage. The request strip keeps the prompt visible. The technical leg plays the fixed disclosure, root menu, technical menu, and hold; the IVR pill pulses during the recorded audio, and the keypad presses 2 at the root and technical menus. The root goes to the strategist; the technical menu is a fast-path hit. Retention and general care navigate with text prompts and stall in hold. Priya lights up at `human`. The orchestrator advances a seven-step care stage and gives each side its next move. Priya and the caller alternate, one model call per turn, each seeing its own previous line, the other side's last line, and that move. Their replies are guarded, spoken with Piper, and shown with source and latency badges. Long digits are spelled for speech. The status moves through VERIFIED, BRIDGED, and OUTCOME. The losing legs are cancelled. `extract_outcome` reads Priya's final line, and the result card shows the complaint ID, the engineer date, zero wait, and zero transfers. Say the line: "An hour of your life, back. Forty-nine rupees."
