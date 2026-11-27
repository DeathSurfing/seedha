# Seedha

Seedha is a paid voice routing service for India. You tell it the company and the problem. It finds the right department, calls several entry points in parallel, navigates the IVR, waits through hold music, and bridges you to a human who can actually fix it.

The promise is not that the queue disappears. It is that you never sit in it, and you never get bounced to the wrong desk.

## Status

Planning. No product code yet.

The architecture and implementation plan is at [docs/plans/2026-11-27_182951-seedha-architecture.md](docs/plans/2026-11-27_182951-seedha-architecture.md).

The navigation design is at [docs/design/navigation.md](docs/design/navigation.md).

The agentic call loop is at [docs/design/agentic-loop.md](docs/design/agentic-loop.md).

## Stack

- Rust 1.85 and newer, axum, tokio, sqlx
- Postgres 16
- Twilio Programmable Voice and Media Streams
- Sarvam Saaras v4 and Bulbul
- Docker Compose, Caddy
- Vite and React for the demo UI

## Why the plan is structured this way

- The leg state machine is pure and I/O-free, so every recorded call is a replayable test.
- The agent is two layers. A reflex parses one menu and picks a digit. A strategist keeps a belief, a plan, and a budget, and decides when to press, wait, go back, ask the user, or escalate.
- The model chooses only among digits that exist in the parsed menu, and a pure guard rejects anything outside it.
- Telephony and speech are traits with mock implementations, so the demo never depends on a live network.
- The routing graph is a database table, not a hardcoded tree, because menus rot.
- The evaluation harness replays production traces and reports time to human, transfers, wrong departments, and agent action accuracy.

## Next step

The first real task is the Twilio outbound DTMF spike. If a call cannot navigate a real menu, the rest of the plan changes.
