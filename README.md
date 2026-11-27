# Seedha

Seedha is a paid voice routing service for India. You tell it the company and the problem. It finds the right department, calls several entry points in parallel, navigates the IVR, waits through hold music, and bridges you to a human who can actually fix it.

The promise is not that the queue disappears. It is that you never sit in it, and you never get bounced to the wrong desk.

## Status

The core is implemented and tested. Telephony, speech, and the live API are stubs.

- `seedha-core` has 39 passing tests across routing, menu parsing, the human detector, the call belief, the plan, and the action guard.
- `seedha-worker` prints a real routing plan from seeded data.
- `seedha-api` serves `GET /api/health`.
- The workspace compiles with `cargo check --workspace`.

## What works now

```bash
cargo test --workspace      # 39 tests
cargo run -p seedha-worker  # prints the Airtel routing preview
cargo run -p seedha-api     # serves http://127.0.0.1:8080/api/health
```

## Documents

- [Architecture and implementation plan](docs/plans/2026-11-27_182951-seedha-architecture.md)
- [Navigation design, the single turn](docs/design/navigation.md)
- [Agentic loop, the call](docs/design/agentic-loop.md)
- [Demo showcase](docs/demo/showcase.md)
- [Clickable live call mock](docs/demo/live-view.html)

## Stack

- Rust 1.96, axum, tokio
- Postgres 16
- Twilio Programmable Voice and Media Streams
- Sarvam Saaras v4 and Bulbul
- Podman Compose
- Vite and React for the live view

## Run it with Podman

The compose file is `deploy/podman-compose.yml` and the image file is `deploy/Containerfile`.

```bash
podman compose -f deploy/podman-compose.yml up -d
curl http://127.0.0.1:8080/api/health
podman compose -f deploy/podman-compose.yml down
```

If `podman compose` is not available, install the standalone `podman-compose` and use the same file.

```bash
podman-compose -f deploy/podman-compose.yml up -d
```

Rootless Podman can bind 8080 and 5432 without extra privileges. The Postgres volume uses the `:Z` label for SELinux hosts. Images are fully qualified so Podman never prompts for a registry short name.

## Why it is structured this way

- The call lifecycle is pure and I/O-free, so every recorded call is a replayable test.
- The agent is two layers. A reflex parses one menu and picks a digit. A strategist keeps a belief, a plan, and a budget, and decides when to press, wait, go back, ask the user, or escalate.
- The model chooses only among digits that exist in the parsed menu, and a pure guard rejects anything outside it.
- Telephony and speech are traits with mock implementations, so the demo never depends on a live network.
- The routing graph is a database table, not a hardcoded tree, because menus rot.
- The evaluation harness replays production traces and reports time to human, transfers, wrong departments, and agent action accuracy.

## Next step

The first real task is the Twilio outbound DTMF spike. If a call cannot navigate a real menu, the rest of the plan changes. After that, connect the mock telephony adapter to the worker so the live view can run the full call without a phone network.
