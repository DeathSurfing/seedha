FROM rust:1.96-slim AS chef
RUN cargo install cargo-chef
WORKDIR /app

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
ARG BIN
COPY --from=planner /app/recipe.json recipe.json
RUN cargo chef cook --release --recipe-path recipe.json
COPY . .
RUN cargo build --release --bin ${BIN}

FROM debian:bookworm-slim AS runtime
RUN apt-get update && apt-get install -y ca-certificates && rm -rf /var/lib/apt/lists/*
ARG BIN
COPY --from=builder /app/target/release/${BIN} /usr/local/bin/app
RUN useradd -m app
USER app
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/app"]
