# Handover context

Last updated: 27 November 2026, from the Mac.

This is the first file to read on the Windows PC. It covers what exists, what does not, how to run the offline demo, and what to build next.

## What Seedha is

A paid voice routing service for India. You tell it the company and the problem. It finds the right department, calls several entry points in parallel, navigates the IVR, waits through hold music, and bridges you to a human who can actually fix it.

The promise is not that the queue disappears. It is that you never sit in it, and you never get bounced to the wrong desk.

The business is per-call routing, not a cut of a refund. Start with Airtel broadband, because the TRAI escalation ladder is public and the pain is universal.

## Current state

### Works

- `seedha-core` has 39 tests across routing, menu parsing, the human detector, the call belief, the plan, and the action guard.
- `seedha-demo` serves a live view at `http://localhost:8080`, runs the whole Airtel call, and streams events over SSE.
- The demo runs end to end with the scripted model. Verified on the Mac: 32 events, two strategist decisions, a human, a verification, a bridge, and an outcome.
- The Ollama adapter is written and compiles. It calls `/api/chat` with `format: "json"`, validates the digit against the menu, and falls back to the scripted model if Ollama is unreachable.
- The `Containerfile` and `podman-compose.yml` are written and the YAML validates.
- The entire workspace compiles with `cargo check --workspace`.

### Not done yet

- The compose stack has not been run on a real machine. Podman and Docker are not installed on the Mac. The first `podman compose up` on the PC is the real test.
- The Ollama path has not been tested against a live Ollama. Only the scripted path has run.
- The IVR is scripted text, not real audio. The browser speaks the prompts with local speech synthesis.
- The model's digit is used for the narrative, but the simulator branch is fixed by the script. If the model picks the wrong digit, the guard corrects it and the demo continues.
- `seedha-api` and `seedha-worker` are still stubs. The offline demo lives in `seedha-demo`.
- Postgres is not in the offline demo. Events are in memory.
- The full agent loop in `seedha-core` is not wired into `seedha-demo`. The demo has its own scripted narrative that calls the model directly.
- The SSE endpoint replays history on every connection. A page refresh mid-demo can duplicate log lines. The visual state is still correct because `started` resets the UI.

## The one command

```bash
podman compose -f deploy/podman-compose.yml up --build -d
```

Open `http://localhost:8080` and press **Start demo**.

If Ollama is not running, the app prints `ollama not reachable ... using the scripted model` and the UI badge shows `scripted`. The demo still runs.

Stop it with:

```bash
podman compose -f deploy/podman-compose.yml down
```

## Windows PC setup with the 4080 Super

The reliable path is native Ollama on Windows, not Ollama inside Podman.

Podman on Windows runs inside a WSL2 VM. Passing an NVIDIA GPU into a container needs the Windows driver, the CUDA WSL driver, and the NVIDIA Container Toolkit inside the Podman machine. That is a one-time setup and it is easy to get wrong. Native Ollama uses the 4080 directly, and the container reaches it over the host alias.

### One-time

1. Install Ollama for Windows from <https://ollama.com>.
2. In PowerShell, make Ollama listen on the Podman host alias and keep the model loaded:
   ```powershell
   setx OLLAMA_HOST "0.0.0.0:11434"
   setx OLLAMA_KEEP_ALIVE "24h"
   ```
   Restart the Ollama app after setting these.
3. Pull the model:
   ```powershell
   ollama pull qwen2.5:14b-instruct-q4_K_M
   ```
4. Confirm the model is loaded and the API answers:
   ```powershell
   curl http://localhost:11434/api/tags
   ```
5. Start the demo:
   ```powershell
   podman compose -f deploy/podman-compose.yml up --build -d
   ```
6. Open `http://localhost:8080`. The badge should show `qwen2.5:14b-instruct-q4_K_M`.

### Why this model

`qwen2.5:14b-instruct-q4_K_M` is about 9 GB. It leaves room on a 16 GB card for a 4K context and the KV cache. It is good at structured JSON and code-mixed Hindi-English.

If you want a little more quality, use `qwen2.5:14b-instruct-q5_K_M`. Do not use a 32B model at Q4 on 16 GB. It will spill to CPU or run out of memory in the middle of the demo.

If the model badge shows `scripted`, the container cannot reach Ollama. Check these in order:

1. `OLLAMA_HOST` is `0.0.0.0:11434`, not `127.0.0.1:11434`.
2. Ollama was restarted after the environment change.
3. `curl http://localhost:11434/api/tags` works on Windows.
4. `curl http://host.containers.internal:11434/api/tags` works from inside the app container.
5. If the host alias fails, set `OLLAMA_BASE_URL` to the Windows LAN IP, for example `http://192.168.1.20:11434`, and allow port 11434 through the Windows firewall.

### If you want everything inside compose

The compose has an `ollama` service under the `gpu` and `cpu` profiles. The `devices` line is commented because it only works after the CDI setup.

```bash
OLLAMA_BASE_URL=http://ollama:11434 podman compose --profile gpu up --build -d
```

The model still has to be pulled inside that container:

```bash
podman exec -it seedha_ollama_1 ollama pull qwen2.5:14b-instruct-q4_K_M
```

## Offline checklist

The demo must run with the network disconnected.

- [ ] Images are present locally: `podman images`.
- [ ] The model is present: `ollama list`.
- [ ] The model stays loaded: `OLLAMA_KEEP_ALIVE=24h`.
- [ ] The page loads from `localhost`, no CDN.
- [ ] Speech synthesis uses installed Windows voices.
- [ ] The demo completes with the network cable pulled.
- [ ] The fallback scripted model works if Ollama is stopped.

The browser speech synthesis is local on Windows. If a Hindi voice is not installed, the prompts still play in English. The demo does not need the Hindi voice to be complete.

## What to build next, in order

### 1. Verify the PC path

Run the one command. Confirm the health endpoint, the page, and the model badge. Do not change code until this works.

```powershell
podman compose -f deploy/podman-compose.yml up --build -d
curl http://localhost:8080/api/health
```

If the build is slow, the first build compiles the Rust workspace inside the container. Later builds use the cargo-chef layer cache.

### 2. Make the model drive the simulator

Today the model's digit is displayed, but the script chooses the next prompt. Change `crates/seedha-demo/src/script.rs` so the returned digit selects the next node in a small `SimNode` graph. That turns the demo from a narrated script into a real loop.

Files:
- `crates/seedha-demo/src/script.rs`
- `crates/seedha-demo/src/state.rs`

### 3. Add real audio

The biggest gap between the demo and the product is that the IVR is text. Add a folder of WAV files for the Airtel prompts, the hold music, and the human greeting. Play them through the browser with the Web Audio API, and show the transcript underneath. This makes the demo feel like a phone call.

Files:
- `crates/seedha-demo/src/ui.html`
- `assets/audio/` (new)

### 4. Add Postgres and the event log

The demo currently keeps events in memory. Add Postgres and write every event to a table so the trace survives a restart and the eval harness can replay it.

Files:
- `crates/seedha-demo/src/state.rs`
- `migrations/` (new)
- `deploy/podman-compose.yml`

### 5. Wire the core agent loop

`seedha-core` has the belief, the plan, the guard, and the human detector. The demo bypasses most of it. Wire the core into the demo so the panel is driven by `CallBelief` and the guard, not by a scripted `Assessment` string.

Files:
- `crates/seedha-demo/src/script.rs`
- `crates/seedha-core/src/agent/`

### 6. Add the eval harness

Record ten runs of the demo. Replay them through the core. Report action accuracy, guard rejections, time to human, and cost per call. This is the number that tells you whether the model is actually better than the fast path.

Files:
- `crates/seedha-demo/src/bin/eval.rs` (new)
- `tests/traces/` (new)

### 7. Only then, real telephony

Twilio or Exotel behind the `Telephony` trait. Spike outbound DTMF before building the adapter. The full design is in `docs/design/navigation.md`.

## Key decisions and why

**One binary for the demo.** `seedha-demo` runs the API, the state, and the scripted call in one process. Fewer moving parts, one container, easier offline. The production split into API and worker is still in the plan.

**The model is constrained by the parser.** The menu parser returns a closed set of digits. The model chooses among them. The guard rejects anything outside the set. This prevents the worst failure, a press into a random department.

**The scripted model is a first-class fallback.** The demo must never fail because Ollama is not ready. The scripted model produces the same shape of decision, so the UI and the guard do not change.

**Native Ollama on Windows.** GPU passthrough into Podman on Windows is possible but fragile. Native Ollama uses the 4080 directly and the container reaches it over the host alias. One command for the app, one-time setup for the model.

**No cloud.** No Twilio, no Sarvam, no hosted LLM. The offline promise is real, and it is also the best demo insurance. Venue wifi cannot break it.

## Known risks

- **Ollama reachability from the container.** This is the top risk. `host.containers.internal` may not resolve on the Podman Windows machine. The fallback is the Windows LAN IP and a firewall rule. Test this before touching the demo narrative.
- **First build time.** The Rust build inside Podman is slow. Use `--build` once, then reuse the image.
- **Model latency.** A 14B at Q4 on a 4080 should answer a short structured prompt in 1 to 2 seconds. If it is slower, lower `num_ctx` or use a smaller model. The demo's `Thinking` event covers the wait.
- **Model quality on Hinglish.** Qwen 2.5 is good at Hindi and English but the menus are English. If you add Hindi menus, test the digit choice on the fixture set.
- **Port conflicts.** 8080 and 11434 must be free.
- **Browser speech synthesis.** It needs a user gesture. The Start button provides it.
- **The scenario is scripted.** The demo is a showcase, not a general IVR navigator. Say that plainly if a judge asks.

## Open questions

1. Is `host.containers.internal` stable on the Podman Windows machine, or should the compose use the LAN IP by default?
2. Does the 4080 Super sustain the 14B model at Q4 with a 4K context, or should the default be Q5 with a 2K context?
3. Do we want a real Airtel call in the demo, or is the offline simulated call enough for the first round?
4. Should the first real integration be Twilio or Exotel, given Indian termination rates?
5. How much of the routing graph is public data and how much is observed?

## Repo map

```text
seedha/
  context.md                      this file
  README.md                       quick start
  Cargo.toml                      workspace
  crates/
    seedha-core/                  domain, routing, menu, belief, guard (39 tests)
    seedha-adapters/              telephony, speech, model, store traits
    seedha-api/                   axum health stub
    seedha-worker/                routing preview
    seedha-demo/                  the offline demo (3 tests)
      src/main.rs                 axum server, SSE, start and reset
      src/state.rs                in-memory event bus
      src/events.rs               the event schema
      src/model.rs                Ollama client and scripted fallback
      src/script.rs               the Airtel call narrative
      src/ui.html                 the live view
  deploy/
    podman-compose.yml            app plus optional Ollama
    Containerfile                 multi-stage Rust build
    .env.example
  docs/
    plans/                        architecture and implementation plan
    design/                       navigation and agentic loop
    demo/                         showcase script and mock
```

## Git history

```text
bc53a25 docs: add architecture and implementation plan
a002b19 docs: add agentic navigation loop and model decision design
d0cc2d4 feat: add tested core workspace and demo showcase
00f84c0 chore: switch compose to podman and containerfile
```

The offline demo commit follows this file.

## The demo script, in one paragraph

Open the page. Press Start. Three legs appear. Retention and general care navigate and stall in hold music. The technical leg asks the strategist twice, and the belief panel shows the assessment, the plan, the confidence, and the latency. A recorded message is ignored. A human is detected. The department is verified. The two losing legs are cancelled. The user's phone rings with the brief. The outcome card shows the complaint ID, the promise date, zero wait, and zero transfers. Say the line: "An hour of your life, back. Forty-nine rupees."
