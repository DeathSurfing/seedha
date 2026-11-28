default: check

# Podman Compose. Override if you use the standalone binary:
#   just compose="podman-compose" up
compose := "podman compose"

# Host-side Postgres for `just migrate` and `just test-db`.
test_db_url := env_var_or_default("TEST_DATABASE_URL", env_var_or_default("DATABASE_URL", "postgres://seedha:seedha@localhost:5433/seedha"))

# Chatterbox 0.5B TTS sidecar venv. This is the demo default.
chatterbox_python := env_var_or_default("CHATTERBOX_PYTHON", "C:/Users/vikk/AppData/Local/Temp/chatterbox-venv/Scripts/python.exe")

# Orpheus 3B TTS sidecar venv. The script prepends LLAMA_CPP_DLL_DIR to PATH.
orpheus_python := env_var_or_default("ORPHEUS_PYTHON", "C:/Users/vikk/AppData/Local/Temp/orpheus-venv/Scripts/python.exe")

check:
    cargo check --workspace

test:
    cargo test --workspace

fmt:
    cargo fmt --all

clippy:
    cargo clippy --workspace --all-targets -- -D warnings

llama:
    "C:/Users/vikk/llama.cpp/b12814/llama-server.exe" --model "C:/Users/vikk/models/Qwen3.5-4B-Q4_K_M.gguf" --host 127.0.0.1 --port 11434 -c 4096 -ngl 99 -np 1 -fa on --alias qwen3.5-4b --jinja --chat-template-kwargs "{\"enable_thinking\":false}"

llama-9b:
    "C:/Users/vikk/llama.cpp/b12814/llama-server.exe" --model "C:/Users/vikk/models/Qwen3.5-9B-Q4_K_M.gguf" --host 127.0.0.1 --port 11434 -c 4096 -ngl 99 -np 1 -fa on --alias qwen3.5-9b --jinja --chat-template-kwargs "{\"enable_thinking\":false}"

# Fast 4B for the recorded demo and the live two-agent e2e test. The 9B is an optional swap on 11434.
llama-fast:
    "C:/Users/vikk/llama.cpp/b12814/llama-server.exe" --model "C:/Users/vikk/models/Qwen3.5-4B-Q4_K_M.gguf" --host 127.0.0.1 --port 11435 -c 8192 -ngl 99 -np 1 -fa on --alias qwen3.5-4b --jinja --chat-template-kwargs "{\"enable_thinking\":false}"

# Live two-agent test against the fast model on 11435. The line, caller, and
# care binaries must be built first. It is not part of `just test`.
e2e:
    cargo build -p seedha-line -p seedha-caller -p seedha-care
    cargo test -p seedha-e2e --test two_agent_e2e -- --ignored --nocapture

# System 1 detector sidecar on 127.0.0.1:11502. Use the separate venv.
system1:
    tools/system1/.venv/Scripts/python.exe tools/system1/server.py --port 11502

# The line broker serves the UI and the line API on 8080.
line:
    cargo run -p seedha-line

caller:
    cargo run -p seedha-caller

care:
    cargo run -p seedha-care

# Detection hill-climb on the frozen boundary set.
detector-eval:
    tools/system1/.venv/Scripts/python.exe tools/detection/eval.py --json-out .audit/detection/eval.json

detector-hillclimb:
    tools/system1/.venv/Scripts/python.exe tools/detection/hillclimb.py

# Chatterbox 0.5B TTS sidecar on 127.0.0.1:11500. The demo falls back to Piper when it is down.
[env('PYTHONIOENCODING', 'utf-8')]
tts:
    "{{chatterbox_python}}" tools/chatterbox_tts_server.py

# Optional Orpheus 3B TTS sidecar on 127.0.0.1:11501. Point the demo at it with
# TTS_URL=http://127.0.0.1:11501.
[env('ORPHEUS_PORT', '11501')]
tts-orpheus:
    "{{orpheus_python}}" tools/orpheus_tts_server.py

up:
    {{compose}} -f deploy/podman-compose.yml up -d

down:
    {{compose}} -f deploy/podman-compose.yml down

db:
    {{compose}} -f deploy/podman-compose.yml up -d postgres

[env('DATABASE_URL', test_db_url)]
migrate:
    cargo run -p seedha-worker --bin migrate

# Postgres integration tests. Set TEST_DATABASE_URL or DATABASE_URL to override.
[env('DATABASE_URL', test_db_url)]
test-db:
    cargo test -p seedha-adapters --test store_ranking -- --ignored

logs:
    {{compose}} -f deploy/podman-compose.yml logs -f

api:
    cargo run -p seedha-api

worker:
    cargo run -p seedha-worker

route:
    cargo run -q -p seedha-worker
