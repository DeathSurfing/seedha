default: check

# Podman Compose. Override if you use the standalone binary:
#   just compose="podman-compose" up
compose := "podman compose"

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

up:
    {{compose}} -f deploy/podman-compose.yml up -d

down:
    {{compose}} -f deploy/podman-compose.yml down

db:
    {{compose}} -f deploy/podman-compose.yml up -d postgres

logs:
    {{compose}} -f deploy/podman-compose.yml logs -f

api:
    cargo run -p seedha-api

worker:
    cargo run -p seedha-worker

route:
    cargo run -q -p seedha-worker
