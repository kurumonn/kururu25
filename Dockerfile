FROM rust:1.97.1-bookworm

WORKDIR /workspace
COPY . .

RUN cargo build --workspace --all-targets \
    && cargo test --workspace
