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
