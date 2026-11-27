# Seedha

Seedha is a paid voice routing service for India. You tell it the company and the problem. It finds the right department, calls several entry points in parallel, navigates the IVR, waits through hold music, and bridges you to a human who can actually fix it.

The promise is not that the queue disappears. It is that you never sit in it, and you never get bounced to the wrong desk.

## Status

The offline demo runs end to end with the scripted model, and the Ollama adapter is wired for a local model. 42 tests pass.

- `seedha-core` has 39 passing tests across routing, menu parsing, the human detector, the call belief, the plan, and the action guard.
- `seedha-demo` serves the live view, runs the whole call, and streams events over SSE.
- The strategist uses Ollama when it is reachable, and falls back to a scripted model when it is not. The demo always runs.

## Run the offline demo

### One command

```bash
podman compose -f deploy/podman-compose.yml up --build -d
```

Open <http://localhost:8080> and press **Start demo**.

If Ollama is not running, the demo still works with the scripted model, and the model badge in the UI says `scripted`.

### Local model on the Windows PC with the 4080 Super

The reliable path is native Ollama on Windows. Podman on Windows runs inside a WSL2 VM, and GPU passthrough to a container needs the NVIDIA driver, the CUDA WSL driver, and the NVIDIA Container Toolkit inside the Podman machine. Native Ollama uses the 4080 directly, and the container reaches it over the host alias.

One-time setup:

1. Install Ollama for Windows from <https://ollama.com>.
2. Make Ollama listen on the Podman host alias. In PowerShell:
   ```powershell
   setx OLLAMA_HOST "0.0.0.0:11434"
   setx OLLAMA_KEEP_ALIVE "24h"
   ```
   Restart the Ollama app after setting these.
3. Pull the model:
   ```powershell
   ollama pull qwen2.5:14b-instruct-q4_K_M
   ```
4. Start the demo:
   ```powershell
   podman compose -f deploy/podman-compose.yml up --build -d
   ```
5. Open <http://localhost:8080>. The model badge should show the Qwen tag.

`qwen2.5:14b-instruct-q4_K_M` is about 9 GB and leaves room on a 16 GB card for context and the KV cache. If you want a little more quality, use `qwen2.5:14b-instruct-q5_K_M`. Do not use a 32B model at Q4 on 16 GB. It will spill to CPU or run out of memory in the middle of the demo.

### Everything inside compose

If the Podman machine has CDI configured for the NVIDIA GPU, use the `gpu` profile. The `devices` line in the compose file is commented because it only works after that setup.

```bash
OLLAMA_BASE_URL=http://ollama:11434 podman compose --profile gpu up --build -d
```

### Offline

Once the images and the model are pulled, the demo needs no network. There is no Twilio, no Sarvam, and no cloud model in the path. The browser uses local speech synthesis for the IVR prompts and the brief.

To prove it, disconnect the network and run the demo again. The page, the call, the model, and the audio all still work.

## What the demo shows

1. A request for Airtel broadband, three days down.
2. Three entry points opened in parallel. Retention, broadband technical, general care.
3. Two legs navigate with the fast path and stall in hold music.
4. The technical leg asks the local strategist twice. The belief panel shows the assessment, the plan, the confidence, the model name, and the latency.
5. A recorded message is ignored. A live human is detected.
6. The department is verified. The losing legs are cancelled.
7. The user's phone rings with a ten-second brief.
8. The outcome card shows the complaint ID, the promise date, the follow-up, zero wait, and zero transfers.

## Documents

- [Architecture and implementation plan](docs/plans/2026-11-27_182951-seedha-architecture.md)
- [Navigation design, the single turn](docs/design/navigation.md)
- [Agentic loop, the call](docs/design/agentic-loop.md)
- [Demo showcase](docs/demo/showcase.md)
- [Handover context](context.md)

## Stack

- Rust 1.96, axum, tokio, reqwest
- Podman Compose and a Containerfile
- Ollama with Qwen 2.5 14B
- The browser's local speech synthesis
- Postgres 16 is planned for the full stack, not used by the offline demo

## Why it is structured this way

- The call lifecycle is pure and I/O-free, so every recorded call is a replayable test.
- The agent is two layers. A reflex parses one menu and picks a digit. A strategist keeps a belief, a plan, and a budget, and decides when to press, wait, go back, ask the user, or escalate.
- The model chooses only among digits that exist in the parsed menu, and a pure guard rejects anything outside it.
- Telephony and speech are traits with mock implementations, so the demo never depends on a live network.
- The routing graph is a database table, not a hardcoded tree, because menus rot.

## Commands

```bash
cargo test --workspace          # 42 tests
cargo run -p seedha-demo        # live demo on http://localhost:8080
cargo run -p seedha-worker      # routing preview
podman compose -f deploy/podman-compose.yml up --build -d
podman compose -f deploy/podman-compose.yml down
```

## Next step

Wire the demo to Postgres and the full orchestrator, then replace the scripted IVR with a recorded audio trace so the local model hears real telephone audio. The first blocker to check on the PC is that Ollama is reachable from the container at `host.containers.internal:11434`.
