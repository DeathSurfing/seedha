default: check

check:
    cargo check --workspace

test:
    cargo test --workspace

fmt:
    cargo fmt --all

clippy:
    cargo clippy --workspace --all-targets -- -D warnings

db:
    docker compose -f deploy/docker-compose.yml up -d postgres

api:
    cargo run -p seedha-api

worker:
    cargo run -p seedha-worker

route:
    cargo run -q -p seedha-worker
