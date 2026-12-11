FROM rust:1.99-slim-bookworm AS builder
RUN apt-get update \
    && apt-get install -y --no-install-recommends perl pkg-config libssl-dev make \
    && rm -rf /var/lib/apt/lists
RUN rustup target add wasm32-unknown-unknown
RUN cargo install cargo-leptos --locked --version 0.3.10
WORKDIR /app
COPY . .
RUN cargo leptos build --release

FROM debian:bookworm-slim AS runtime
RUN useradd --create-home --uid 10001 appuser
WORKDIR /app
COPY --from=builder /app/target/release/avatar-leptos /usr/local/bin/avatar-leptos
ENV PORT=8099 \
    RUST_LOG=info
USER appuser
EXPOSE 8099
ENTRYPOINT ["avatar-leptos"]
