# Handover context

Last updated: 28 November 2026, from the Windows PC with the RTX 4080 Super. The two-agent orb demo is on `feat/recorded-demo`.

This is the first file to read on the Windows PC. It covers what exists, what does not, how to run the offline demo, and what to build next.

## What Seedha is

A paid voice routing service for India. You tell it the company and the problem. It finds the right department, calls several entry points in parallel, navigates the IVR, waits through hold music, and bridges you to a human who can actually fix it.

The promise is not that the queue disappears. It is that you never sit in it, and you never get bounced to the wrong desk.

The business is per-call routing, not a cut of a refund. Start with Airtel broadband, because the TRAI escalation ladder is public and the pain is universal.

## Current state

### Works

- `seedha-core` has 184 tests across routing, menu parsing, the turn classifier, the leg state machine, the human detector, the call belief, the plan, the guard, the fast path, the ask registry, the brief, outcome extraction, consent, department verification, the navigation eval, and the deterministic support tools.
- `seedha-adapters` and `seedha-worker` have 56 tests across the mock telephony and speech contracts, the Twilio and Sarvam adapters, the far-end denoiser, the leg runner, the supervisor, the event writer, and the replay. The Airtel trace replays to 3 legs, 2 humans, first human at 90 s, one transfer, and zero wrong departments.
- Inbound far-end audio is denoised before transcription. `ActiveLeg::on_media` runs `Denoiser::process` first: 8 kHz mono PCM16 is resampled to 48 kHz, cleaned with `nnnoiseless` (an RNNoise port, BSD-3), and resampled back; mu-law is decoded to PCM; a valid 8 kHz mono PCM16 WAV is parsed and rebuilt. RNNoise's VAD replaces the chunk's `speech` level with the 90th-percentile frame probability, gated below 0.5 to 0. Text chunks and other rates or channel counts pass through unchanged, so the mock and replay fixtures keep their fixture levels. On the 23.9 s `assets/audio/ivr-root.wav` with deterministic white noise at 5 dB SNR, the quiet-frame noise floor fell 13.07 dB, speech RMS fell 0.75 dB, a noisy 2 s speech chunk scored 0.998 on the VAD, and a quiet noise-only chunk scored 0.0, as did a loud noise-only chunk. Only PCM is tested; the demo and the Twilio adapter still have no inbound media path. The denoiser expects utterance-sized chunks; the live 20 ms chunker is not built.
- `seedha-demo` has 32 tests, serves the two-agent orb view at `http://localhost:8080`, runs the whole Airtel scenario, and streams events over SSE. It serves four fixed clips from `GET /audio/{file}` and generated replies from `GET /audio/generated/{file}`, with flat `.wav` name checks on both. The view opens on the request intake, shows the request in a strip, draws the IVR keypad with the current menu digits, and keeps the full call plus the IVR path and one compact line per tool call in a transcript drawer.
- The technical leg plays four fixed Piper WAV clips from `assets/audio/`: the disclosure, a synthetic Airtel-style root IVR with options 1-9, a synthetic Airtel-style technical IVR with options 1-9, and the hold. `clips.json` holds their transcript and durations (root 23.9 s, technical 22.7 s, hold 11.2 s, disclosure 4.4 s); the browser plays them through one `<audio>` element. The fixed menu lines were transcribed with `Qwen3-ASR-0.6B` on llama.cpp; `assets/audio/asr.json` holds that output.
- Priya and the prober are both generated at runtime with `qwen3.5-4b` on `127.0.0.1:11435` and spoken with Chatterbox 0.5B through a local sidecar into `reply-<uuid>.wav` at 24 kHz mono int16. The sidecar clones `assets/audio/voices/priya.wav` (Kathleen) for `priya`/`tara` and `assets/audio/voices/prober.wav` (Danny) for `prober`/`dan`; both are synthetic Piper clips, not a real person. Orpheus 3B on 11501 is the optional slower mode, and Piper is the fallback. Each side keeps its own message history: its own lines as `assistant`, the other side's lines as `user`, and its own native OpenAI tool calls and tool results. A tool-using turn allows up to three tool rounds. The care agent never sees the intake request. The prober's prompt carries it. No line is scripted, and the one opening instruction tells the prober to run the customer lookup and put the outage first. Priya opens after the hold with her greeting, name, AI disclosure, and a question about how she can help. The prober's first spoken line states the outage with the request's own duration words and the red light, then asks to get it fixed or for a human. It never asks whether the other side is an AI or a human. It calls `lookup_customer` before that line and `check_complaint` after Priya gives the ID. Priya asks for the mobile and restart after the issue, then calls `lookup_account` and `run_line_test`, then `create_complaint`, `book_visit`, and `issue_credit` after the caller agrees. Her tools are offered by phase: none before the mobile, the account and line test after the mobile, and the complaint, visit, and credit after agreement; `transfer_to_human` appears only when the caller asks for a human after the line test. The fixed complaint ID, visit date, and credit come from the tool results. The demo samples at temperature 0.3 so the wording varies between runs; the live e2e test stays at 0. The drawer shows one compact line per call. `clean_request` flattens whitespace and replaces angle brackets with spaces as input cleanup, not prompt-injection protection. The request only drives this fixed broadband scenario. The final run produced 8 generated lines and 7 tool calls with no guard fallback.
- Orpheus performs expression tags such as `<sigh>` and `<chuckle>` as sound. Chatterbox cannot, so its sidecar strips the same tags before synthesis. Priya may use a `<sigh>` in a later line after she hears the outage and a `<chuckle>` when the caller thanks her, and the prober a `<chuckle>` at the close. `spoken_form` keeps the tags for the audio, and `strip_expression_tags` removes them from the caption and transcript, so the page never shows a tag.
- The Chatterbox sidecar is `tools/chatterbox_tts_server.py` on `127.0.0.1:11500`, started with `just tts`. It loads `ResembleAI/chatterbox`, 0.5B and MIT, on CUDA with `exaggeration=0.7` and `cfg_weight=0.3`, and returns 24 kHz mono int16. It loads in 7.5 s and synthesizes a line in 4.0 s to 8.5 s in the live run. The venv is `C:\Users\vikk\AppData\Local\Temp\chatterbox-venv`; resemble-perth needs `setuptools<81` for `pkg_resources`, or the watermarker is `None` and the model fails to load. The sidecar may add the Perth implicit watermark. The optional Orpheus sidecar is `tools/orpheus_tts_server.py` on `127.0.0.1:11501`, started with `just tts-orpheus`. It loads `isaiahbjork/orpheus-3b-0.1-ft-Q4_K_M-GGUF` (Apache-2.0, `orpheus-cpp` MIT), needs the CUDA DLLs at `C:\Users\vikk\llama.cpp\b12814` on `PATH`, and took 22 s to 48 s per live line. On a connection error, a non-200, or an invalid WAV, the demo uses Piper, which speaks the stripped text, and still runs.
- The guards reject OTPs, human claims, invented complaint IDs, a complaint ID before the visit is agreed, and carrier actions or promises by the prober. A rejected turn speaks a safe fallback and the transcript shows `guard`. The normal run has zero `guard` badges.
- `spoken_form` makes the sidecars and Piper read long digit runs one digit at a time. The phone and complaint ID are digit-by-digit; dates and times stay natural. The tags survive `spoken_form` and are stripped from the visible text. The transcript keeps the normal form.
- The orb stage uses a Web Audio analyser only while a clip plays. The speaking side is a WebGL2 ring, a vanilla port of the React Bits Orb (MIT), whose wobble follows the voice level; the listening side is three long dots and its outer ring fades out. The active side still scales with the analyser, the IVR pill pulses during the recorded IVR and hold, Priya lights at `human`, the arc flows at `bridged`, and the result card rises at `outcome`. The page is one offline HTML file with no CDN or React; if WebGL2 is unavailable, the previous CSS orb is the fallback.
- `seedha-api` serves request intake, the live request view, SSE with `Last-Event-ID` resume, and the graph routes. It owns Postgres, the supervisor, the event bus, and the in-memory runtime. It has 9 integration tests and 3 unit tests; the integration tests use a fake store.
- The live view is one offline HTML page served by the API. It has the request form with consent, the plan, three leg cards fed by SSE, the human panel that changes from verification pending to verified, the brief, the outcome card, the event log, and the graph admin. A request deep link survives a refresh.
- The API verifies the department in a real exchange, bridges the user only after confirmation, plays the brief, and captures the complaint id and promise date. A wrong department gets one transfer, then an escalation.
- Postgres has the seven-table schema, the Airtel seed with five broadband outage entry points, a `PostgresStore` that ranks by the observed p50 wait, and the consent fields from migration 0003. Seven integration tests run with `just test-db`.
- The Twilio and Sarvam adapters are behind transport traits with fakes and a recorded Sarvam cassette. The tests never touch the network. The Twilio adapter resolves the opaque graph channel to an E.164 number through its config.
- The nine-option IVR build was verified end to end on this PC with llama.cpp `qwen3.5-4b` on 11435 and the Chatterbox sidecar on 11500. The 1280x800 run took 137.1 s and the 390x667 run 136.7 s, against 111.5 s and 108.4 s for the opening-fix build; the 23.9 s root menu and 22.7 s technical menu add about 26 s. Each run produced 10 speech turns: 2 recorded and 8 generated, plus 2 recorded IVR prompt clips. All 8 generated lines came from Chatterbox, with 6.0 s to 15.6 s of audio per line on the 1280x800 run. Both runs had zero `guard` badges, 7 tool calls, and 19 drawer turns including the two IVR prompts and 7 tool lines. Priya spoke first with her greeting, name, AI disclosure, and help question. The prober's first line was the three-day outage and red light, and it never asked whether the other side was an AI or a human. Priya's raw final line and the prober's close carried a `<chuckle>`, and one line-test line carried a `<sigh>`; the demo log holds the raw lines, and every `Speech` event, the caption, and the drawer carry the stripped text. Priya took the mobile and restart, the line test found a fault, the prober agreed to the visit and asked for the complaint ID and credit, and Priya gave `AIRTEL-4821`, 29 November 2026, 10:00-12:00, and `CR-3DAY-4821` from the tools. The prober verified the complaint with `check_complaint`. The outcome was `AIRTEL-4821`, 29 November 2026, 10:00-12:00, 30 Nov 11 am, zero wait, zero transfers. The result card is a simulated demo outcome, not an observed carrier result. The root and technical menus were read from the recorded audio and the page showed 1-9 on both. Qwen3-ASR transcribed all nine options on both clips; it heard the synthetic brand name as `Artil`. The earlier Piper build also ran a five-day request in 91 s. The run JSONs are `ivr-nine-run.json` and `ivr-nine-mobile-run.json`, the keypad measurements are `ivr-nine-keypad-mobile.json`, and the screenshots are the `ivr-nine-*` set in the local session temp folder, `C:\Users\vikk\AppData\Local\Temp\opencode` on this PC. These evidence files are local session artifacts. They are not committed to the PR or the repository.
- The earlier build's Piper run, with `TTS_URL` on a dead port, fell back for all 7 generated lines in 92.7 s: 16 kHz WAVs, zero `guard` badges, the same 7 tool calls and outcome, no console error, and no overflow. Piper gets the stripped text, so Qwen3-ASR transcribes the line cleanly instead of hearing the tag name. `piper-fallback-demo-run.json` holds the run. The opening-fix path was not re-run on Piper.
- The orb page was checked in Chromium at 1280x800 and 390x667 on the nine-option IVR build, with no horizontal overflow and no console errors. The keypad showed 1-9 on the root and technical menus, pressed 2 at both, then hid at hold. It is a 3x3 grid at both viewports; at 390x667 it measured 190x138 and the page had zero horizontal overflow while each menu played. Priya lit at `human`, the status reached VERIFIED, BRIDGED, and CALL ENDED, the drawer held 19 turns including the 7 tool lines, and the result card showed `AIRTEL-4821` and 29 November 2026. The 390x667 result and drawer had no horizontal overflow; the page scrolls vertically to the footer because the nine-option caption is taller than the viewport. At 390x667 the orb labels hide when the result card opens, so they do not overlap the card. The drawer's modal focus behavior is unchanged from the earlier build: in Chromium, the background is inert, Tab and Shift+Tab stay inside, Escape closes it, and focus returns to Transcript. This is a Chromium check, not a cross-browser audit. Screenshots: `ivr-nine-desktop-intake.png`, `ivr-nine-desktop-root-clean.png`, `ivr-nine-desktop-technical-clean.png`, `ivr-nine-desktop-result.png`, `ivr-nine-desktop-drawer.png`, `ivr-nine-mobile-intake-final.png`, `ivr-nine-mobile-root-clean.png`, `ivr-nine-mobile-technical-clean.png`, `ivr-nine-mobile-priya-final.png`, `ivr-nine-mobile-result-final.png`, and `ivr-nine-mobile-drawer-final.png` in the local session temp folder. These screenshot files are local session artifacts, not committed to the PR or the repository.
- The orb states were verified on the final build at 1280x800 and 390x667. The assistant spoke and Priya stayed idle during the disclosure, both were idle during the IVR, and each listener showed three dots at opacity 1 with its outer ring at 0 while the other spoke. Both viewports used WebGL, with no console error or horizontal overflow. The full 1280x800 call took 147.1 s, made 7 tool calls, held 19 drawer turns, had zero `guard` badges, and ended on `AIRTEL-4821`. The 390x667 run reached the same states with 27px dots. Screenshots `orb-final-1280-*`, `orb-390-*-listening-final.png`, and the 6 s `orb-wobble.mp4` are local session artifacts.
- The model client speaks the OpenAI-compatible API at `/v1/chat/completions`, reads the loaded model from `/v1/models`, constrains the menu digit with a JSON schema, and sends native OpenAI `tools` for both agents. It parses `message.tool_calls`, executes them with the shared `DemoTools`, appends the assistant tool-call message and the `tool` result message, then calls the model again. The final reply is plain text. It falls back to the scripted, tool-free model when llama.cpp is unreachable.
- llama.cpp build `b12814` (Windows CUDA 12.4) is installed at `C:\Users\vikk\llama.cpp\b12814` and detects the 4080 with 15,061 MiB free.
- The compose file and the `Containerfile` exist and the YAML validates. The compose file no longer has an Ollama service.
- The entire workspace compiles with `cargo check --workspace`. All 284 tests pass, 8 are ignored, and clippy with `-D warnings` and `cargo fmt --all -- --check` are clean.

### Not done yet

- The compose stack has not been run on this PC. The Podman machine is stopped and has only 2 GB of RAM. Run `podman machine set --memory 8192` before the first `podman compose up`.
- The demo has not been run inside the container against the native llama.cpp server. That is the first container test.
- The fixed IVR is a synthetic Airtel-style menu with options 1-9, not Airtel's own prompts. The technical leg has the fixed IVR, hold, and disclosure, plus a fully generated two-agent conversation. Retention and care remain text-only visual legs. The menu lines were transcribed with Qwen3-ASR 0.6B.
- The technical leg runs the real parser, fast path, model, two-agent conversation, TTS, and guards. The retention and care legs are scripted for the showcase.
- The API live view shows the verified department, the brief, the bridge, and the outcome. The ask-user channel is still not wired.
- The offline demo still does not use Postgres. Its events stay in memory. The API is the Postgres path.
- The API does not persist call legs or call events in phase 4A. Live legs and the event history stay in memory; the writer is wired to the runner but not to Postgres.
- The API emits `human_detected`, then `verified` only after the department reply. A wrong department gets one transfer, then an escalation.
- The API still uses the mock telephony and speech adapters. The Twilio and Sarvam adapters are library code with cassettes; the disclosure and dial gate are in the runner. Twilio audio playback needs a public clip URL or Media Streams; the adapter currently plays text clips through `<Say>` and maps the channel to an E.164 number through its config. The denoiser is wired and tested on PCM, but there is no inbound media path in the demo or in the Twilio adapter, so no live call ever reaches it. Sarvam is sent `chunk.wav_bytes()`, so PCM16 and mu-law chunks gain a WAV header.
- The full agent loop in `seedha-core` is not wired into `seedha-demo`. The demo uses the shared `seedha-core` tools and its own two-agent tool loop, but not the leg state machine or the orchestrator. The demo's call sequence is fixed even though both agents' turns and tool calls are generated. The orchestrator supplies each side's next move; neither agent chooses what to do.
- The SSE endpoint replays history only while a call is running. A refresh mid-demo rebuilds the orbs, captions, history, and result from the `started` reset. Audio stays silent until Replay is pressed, because the browser needs a gesture. A refresh after the call ends shows the intake and does not rebuild the last result.

## The one command

The app is one command. The model is a separate, one-time process.

```powershell
# terminal 1, once per boot
just llama-fast

# terminal 2
podman machine set --memory 8192   # one time
podman machine start
podman compose -f deploy/podman-compose.yml up --build -d
```

Open `http://localhost:8080`. The page opens on the request intake with a sample Airtel broadband prompt. Edit it or keep it, then press **Connect the agent**. The technical leg plays the fixed disclosure, IVR, and hold. Priya and the caller are both generated by llama.cpp and spoken with Chatterbox 0.5B, with Orpheus 3B as an optional mode and Piper as the fallback. The request strip keeps the prompt visible, and the IVR keypad shows the digits the technical leg presses. The footer says "Synthetic Airtel-style IVR and hold are recorded. The care agent and assistant are generated. No live call is placed."

The Chatterbox sidecar runs on `http://127.0.0.1:11500`. Start it with `just tts`, or point the demo elsewhere with `TTS_URL`; `ORPHEUS_TTS_URL` still works as an alias. The venv and the torch install are in the README. The model loads in 7.5 s. The optional Orpheus sidecar runs on 11501 with `just tts-orpheus` and `TTS_URL=http://127.0.0.1:11501`; its venv, CUDA wheel, DLL path, and gated base model are in the README.

If llama.cpp is not running, the app prints `llama.cpp not reachable ... using the scripted model` and the UI badge shows `scripted (no tools)`. The demo still runs. The earlier build's model-down run produced 13 turns, 11 scripted, zero tool calls, zero `guard` badges, and `AIRTEL-4821` in 99 s; `tool-demo-offline.json` holds the run. The opening-fix scripted order starts with Priya's greeting and disclosure, and the scripted two-history unit test covers it; the full model-down path was not re-run. If the TTS sidecar is down, the same line is synthesized with Piper. If Piper is also missing or fails, the page speaks the generated text with browser speech synthesis. The tool-using build has not been re-run on the Piper-down path; the earlier build produced 10 drawer turns, 6 generated lines with no audio URL, zero `guard` badges, and `AIRTEL-4821`, with no console errors. Both evidence files are local session artifacts in the session temp folder, not committed to the PR.

Stop it with:

```powershell
podman compose -f deploy/podman-compose.yml down
```

## Live two-agent test

The recorded demo and the live end-to-end test share the fast 4B on port 11435. The 9B on 11434 is an optional swap for the demo.

```powershell
just llama-fast   # 4B on 127.0.0.1:11435, alias qwen3.5-4b, 8192 context
just e2e
```

`just e2e` runs `cargo test -p seedha-demo --test two_agent_e2e -- --ignored --nocapture`. The test is ignored by default, so `cargo test --workspace` needs no model. It keeps two independent message histories: Priya is an Airtel AI support agent who opens the call, and the prober is an AI assistant calling about the customer's outage. Each side sees its own previous lines as `assistant`, the other side's lines as `user`, and its own native tool calls and tool results. Neither side is scripted and there is no fallback. A missing model fails the test. The test stays at temperature 0 so its assertions are stable; the demo samples at 0.3.

The test gives each side native OpenAI function tools from `seedha-core`. Priya opens with a greeting and her AI disclosure. The prober's first line states the three-day outage and red light and never asks whether the other side is an AI or a human. The prober runs `lookup_customer` before that line and verifies the complaint after Priya gives the ID. Priya looks up the account, runs a line test, creates the complaint, books the visit, and issues the credit. A tool-using turn allows up to three tool rounds, and the final reply must be spoken text. The prober is offered the verifier only after the complaint ID appears, so it cannot invent one. The test asserts Priya's greeting and AI disclosure, the prober's issue-first opening and no AI/human question, that Priya does not ask for the mobile before the issue, the mobile exchange, all five Priya support calls, both prober lookups, the complaint ID before the visit agreement, the final `AIRTEL-4821`, 29 November, and `CR-3DAY-4821`, and at most eight prober turns. It fails when Priya gives the complaint ID before the prober agrees to the visit, when she claims to be human, when a Priya tool fails, or when the prober never verifies the complaint and credit. On start it reads `/v1/models` and rejects a missing alias, the 9B, and any inkling or looped-transformer name: `inkling`, `loop`, `looped`, `ouro`, `huginn`, `rwkv`. It passes in 4.5 s to 5.0 s with four prober turns. A missing alias fails before the call starts with the available model names in the message.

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
   just llama-fast
   ```
5. Confirm the API answers at port 11435:
   ```powershell
   curl http://localhost:11435/v1/models
   ```
6. Start the app, open `http://localhost:8080`. The badge should show `qwen3.5-4b`.

### Why this model

`Qwen3.5-4B-Q4_K_M` is 2.7 GB. It leaves room on a 16 GB card for 8K context and the compute buffers, and it answered short strategist turns in 544 ms and 819 ms in an earlier two-turn run. `Qwen3.5-9B-Q4_K_M` is 5.7 GB and answered in 1046 ms and 1468 ms. Use the 9B only if the Hinglish fixture set shows a quality gap. `just llama-9b` starts it.

Do not use a 26B to 35B MoE at Q4 on this card. The weights alone are 16 GB to 22 GB and the model spills to CPU. The same applies to a 24B dense model.

If the model badge shows `scripted (no tools)`, the app cannot reach llama.cpp. Check these in order:

1. `llama-server` is running on port 11435.
2. `curl http://localhost:11435/v1/models` works on Windows.
3. `curl http://host.containers.internal:11435/v1/models` works from inside the app container.
4. If the host alias fails, set `LLAMA_BASE_URL` to the Windows LAN IP, for example `http://192.168.1.20:11435`, and allow port 11435 through the Windows firewall.

## Offline checklist

The demo must run with the network disconnected.

- [ ] The llama.cpp binaries are present locally.
- [ ] The GGUF is present locally: `C:\Users\vikk\models\Qwen3.5-4B-Q4_K_M.gguf`.
- [ ] The server stays up: `just llama-fast`.
- [ ] The page loads from `localhost`, no CDN.
- [ ] The Chatterbox venv is at `C:\Users\vikk\AppData\Local\Temp\chatterbox-venv`, CUDA torch and `chatterbox-tts` are installed, and `just tts` serves `127.0.0.1:11500`.
- [ ] The optional Orpheus venv is at `C:\Users\vikk\AppData\Local\Temp\orpheus-venv`, and `just tts-orpheus` serves `127.0.0.1:11501`.
- [ ] The CUDA DLLs are at `C:\Users\vikk\llama.cpp\b12814`, or `LLAMA_CPP_DLL_DIR` points at them.
- [ ] The fixed WAVs are present under `assets/audio/`.
- [ ] Piper is present at `C:\Users\vikk\piper\piper\piper.exe`, with Danny at `C:\Users\vikk\piper\voices\en_US-danny-low.onnx` and Kathleen at `C:\Users\vikk\piper\voices\en_US-kathleen-low.onnx`.
- [ ] The demo completes with the network cable pulled.
- [ ] The fallback scripted model works if llama.cpp is stopped.

The fixed clips are served by the demo binary from `assets/audio/`. Both conversation agents are synthesized locally by Chatterbox 0.5B, Priya from `assets/audio/voices/priya.wav` and the caller from `assets/audio/voices/prober.wav`, and served from `/audio/generated/`. Piper is the fallback, and browser speech is the last resort. `spoken_form` reads long digit runs one digit at a time. The first clip starts on the Connect click, which gives the browser its playback gesture. A refresh mid-demo replays state silently until Replay is pressed. No live call is placed.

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

**The fixed Airtel-style IVR is ours.** The technical leg uses four WAVs generated with Piper: the disclosure, a synthetic Airtel-style root IVR with options 1-9, a synthetic Airtel-style technical IVR with options 1-9, and the hold. The fixed transcript comes from `clips.json`, and the menu lines were transcribed with `Qwen3-ASR-0.6B` on llama.cpp. The footer says "Synthetic Airtel-style IVR and hold are recorded. The care agent and assistant are generated. No live call is placed." It never claims a real Airtel call.

**Both conversation agents are generated, not recorded.** The demo runs a turn-based loop with a prober model and a care model. Each side keeps its own message history, including its own native OpenAI tool calls and tool results. The prober's prompt carries the intake request; the care agent never sees the request. No stage move is supplied, so each side decides what to say from the conversation. The live turn sends the OpenAI `tools` definitions, executes any `message.tool_calls` with the shared `DemoTools`, appends the assistant tool-call message and the `tool` result, and calls the model again for up to three rounds. The final reply is plain text, guarded, and spoken with Chatterbox 0.5B, with Orpheus 3B as an optional mode and Piper as the fallback. Rejected turns speak a safe fallback and show `guard`. The guards enforce OTP, human-claim, complaint-ID, and carrier-action safety without constraining the order of the conversation. The scripted fallback cannot call tools and is labelled `scripted (no tools)`.

**Long numbers are spelled for speech.** `spoken_form` splits digit runs of four or more, so the mobile and complaint ID are digit-by-digit. Dates, times, and short numbers stay natural. The transcript keeps the normal form.

## Known risks

- **llama.cpp reachability from the container.** `host.containers.internal` may not resolve on the Podman Windows machine. The fallback is the Windows LAN IP and a firewall rule. Test this before touching the demo narrative.
- **Podman machine memory.** The default machine has 2 GB. Postgres and a Rust build will struggle. Set it to 8 GB before the first compose run.
- **First build time.** The Rust build inside Podman is slow. Use `--build` once, then reuse the image.
- **Model latency.** The 4B answers a short structured prompt in about 0.5 s to 0.8 s on this card. The 9B is about 1.0 s to 1.5 s. The demo's `Thinking` event covers the wait.
- **Model quality on Hinglish.** Qwen3.5 is strong on Hindi and English. The eval fixture set is the real test. If it fails, switch to the 9B or Gemma 4 12B.
- **Port conflicts.** 8080 and 11435 must be free.
- **Audio playback.** It needs a user gesture. The Start button provides it; Replay re-arms it after a refresh. The fixed clips and generated WAVs are local, so no network is involved.
- **Generated reply quality.** The 4B sometimes combines two care questions in one turn, or turns the prober's first line into a greeting instead of the outage. The prompts push one question at a time, state that the prober's first line is the issue, and forbid the complaint ID before agreement. The demo samples at 0.3, so wording varies; the care tools are offered by phase, so a wrong-phase lookup has nothing to call. A turn that still trips a guard is replaced with the safe fallback labelled `guard`. A tool round that never reaches a spoken line falls back to the scripted, tool-free reply. A duplicate tool call in the final turn can still exhaust the three-round budget; the first opening-fix run hit that on a repeated `issue_credit`, and the gated final turn has passed since.
- **Tool-call latency.** A turn with tools makes two to four model calls. The default run's generated lines took 0.2 s to 0.6 s each, and the tool calls add small amounts on top. The demo's `Thinking` event and the prepared-next-turn scheduler hide most of it.
- **The scenario is scripted.** The demo is a showcase, not a general IVR navigator. The fixed voice is a synthetic Airtel-style IVR with options 1-9, not a carrier recording. Both conversation agents are generated, and neither receives a stage move, but the scenario is fixed and the request only drives this broadband call. The fixed complaint ID, visit date, and credit come from deterministic demo tools, not a carrier system. The result card is a simulated demo outcome, not an observed carrier result. The request cleanup replaces angle brackets with spaces before the model sees the text, as input cleanup rather than prompt-injection protection. Say all of these plainly if a judge asks.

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
    seedha-core/                  domain, routing, menu, leg machine, agent, support tools (184 tests)
    seedha-adapters/              telephony, speech, Twilio, Sarvam, denoiser, store, mocks, PostgresStore (44 tests, 7 DB tests)
    seedha-api/                   request API, SSE, graph routes, runtime, live view (12 tests)
    seedha-worker/                leg runner, supervisor, writer, replay, migrate (12 tests)
    seedha-demo/                  the two-agent orb demo (32 tests)
      src/main.rs                 axum server, SSE, fixed and generated audio routes, orb page test
      src/state.rs                in-memory event bus
      src/events.rs               the event schema, including the compact tool event
      src/model.rs                llama.cpp client, native tool-aware agent turn, scripted fallback
      src/script.rs               the fixed call sequence, tool loop, guards, independent histories
      src/tts.rs                  TTS sidecar then Piper synthesis, voice mapping, expression tags, spoken_form, WAV duration parsing
      src/ui.html                 the request intake, two-orb stage, IVR keypad, and transcript drawer
  assets/
    audio/                        four fixed Piper clips, the Chatterbox voice references, and the generated-reply route
      clips.json                  four fixed clip ids, files, speakers, text, durations
      asr.json                    the Qwen3-ASR 0.6B transcript used for the check
      *.wav                       four fixed clips
      voices/priya.wav            synthetic Piper reference for the Priya clone
      voices/prober.wav           synthetic Piper reference for the prober clone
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

Open the page. Press Start and connect the sample request, or edit it first. Two orbs float on a dark stage. The request strip keeps the prompt visible. The technical leg plays the fixed disclosure, root menu, technical menu, and hold; the IVR pill pulses during the recorded audio, and the keypad presses 2 at the root and technical menus. The root goes to the strategist; the technical menu is a fast-path hit. Retention and general care navigate with text prompts and stall in hold. Priya lights up at `human`. Priya opens with her greeting, name, AI disclosure, and help question, then she and the prober alternate, each keeping its own history and making native tool calls through the shared `seedha-core` tools. The prober calls `lookup_customer` before its first line and states the outage and red light; Priya asks for the mobile and restart, calls `lookup_account` and `run_line_test`, and after the visit agreement calls `create_complaint`, `book_visit`, and `issue_credit` before she gives the tool results. The prober verifies with `check_complaint` and thanks her. The prober carries the request, and the care agent never sees it. No line is scripted; the only opening instruction tells the prober to run the lookup and put the outage first. Their spoken replies are guarded and spoken with Chatterbox; the drawer shows a compact line per tool call. Long digits are spelled for speech. The status moves through VERIFIED, BRIDGED, and OUTCOME. The losing legs are cancelled. `extract_outcome` and the tool results fill the result card with the complaint ID, the 29 November 2026 visit, zero wait, and zero transfers. If Priya only offers a human transfer, the card shows a human handoff. Say the line: "An hour of your life, back. Forty-nine rupees."
