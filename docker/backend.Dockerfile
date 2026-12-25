# syntax=docker/dockerfile:1.4
# Shared image for the three backend deployables (api / mcp / workers);
# docker-compose overrides the command per service.

# Stage 1: build the one binary (version pinned in rust-toolchain.toml)
FROM rust:1.100.0-slim-bookworm AS build

WORKDIR /app
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates/ crates/
COPY db/ db/
COPY deploy/ deploy/
# The cache is not part of the image, so the binary is copied out of it.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    cargo build --release --locked --package cyberarche-server && \
    cp target/release/cyberarche /usr/local/bin/cyberarche

# Stage 2: production
FROM debian:bookworm-slim AS production

RUN apt-get update && \
    apt-get install --yes --no-install-recommends ca-certificates && \
    rm -rf /var/lib/apt/lists/*

COPY --from=build /usr/local/bin/cyberarche /usr/local/bin/cyberarche

# Non-root user that owns the mount point of the blob volume. The uid is fixed:
# files in existing volumes belong to it.
RUN useradd --uid 1000 --create-home appuser && \
    mkdir -p /data/blobs && \
    chown -R appuser:appuser /data
USER appuser
WORKDIR /home/appuser

# NO `EXPOSE` here. This image serves api (8000), mcp (8100), and workers
# (none); each service declares its own `expose` in docker-compose. An image
# EXPOSE would merge with it, leaving the mcp container with two exposed
# ports — Traefik then cannot pick one and answers 502 on the public domain.

# Default command = API (migrations first; exec so SIGTERM reaches the server).
CMD ["sh", "-c", "cyberarche migrate && exec cyberarche api"]
