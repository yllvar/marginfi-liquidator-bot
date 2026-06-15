FROM rust:1.85-slim-bookworm AS builder
WORKDIR /app
COPY ./src ./src
COPY ./Cargo.toml ./Cargo.toml
COPY ./Cargo.lock ./Cargo.lock
COPY ./Dockerfile ./Dockerfile
COPY ./railway.json ./railway.json
RUN cargo build --release --bin marginfi-liquidator

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/target/release/marginfi-liquidator /usr/local/bin/marginfi-liquidator
CMD ["marginfi-liquidator"]