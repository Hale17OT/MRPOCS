# -----------------------------------------------------------------------------
# Stage 1: planner - compute dependency graph via cargo-chef so changes to
# source files do not invalidate the dependency build cache.
# -----------------------------------------------------------------------------
FROM rust:1-bookworm AS chef
WORKDIR /workspace
RUN cargo install cargo-chef --version ^0.1
FROM chef AS planner
COPY Cargo.toml Cargo.lock* /workspace/
COPY crates /workspace/crates
RUN cargo chef prepare --recipe-path recipe.json
# -----------------------------------------------------------------------------
# Stage 2: deps - build dependency-only layer using the recipe.
# -----------------------------------------------------------------------------
FROM chef AS deps
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
    libpq-dev pkg-config build-essential ca-certificates jq \
    && rm -rf /var/lib/apt/lists/*
COPY --from=planner /workspace/recipe.json /workspace/recipe.json
RUN cargo chef cook --release --recipe-path recipe.json
# Pre-build the test profile so unit tests link against cached dependencies.
RUN cargo chef cook --release --tests --recipe-path recipe.json
# -----------------------------------------------------------------------------
# Stage 3: builder - compile workspace and test binaries.
# -----------------------------------------------------------------------------
FROM deps AS builder
COPY Cargo.toml Cargo.lock* diesel.toml /workspace/
COPY crates /workspace/crates
COPY migrations /workspace/migrations
# Production binary.
RUN cargo build --release --bin mrp-api
# Pre-compiled test binaries: --no-run produces the executables but does not
# invoke them. We harvest them into /workspace/test-bins so the runtime image
# can dispatch them without needing the toolchain.
RUN set -eux; \
    mkdir -p /workspace/test-bins; \
    cargo test --workspace --release --no-run --message-format=json-render-diagnostics \
    > /tmp/cargo-test.json; \
    jq -r 'select(.profile.test == true) | .executable | select(. != null)' \
    /tmp/cargo-test.json \
    | while read -r bin; do \
    cp "$bin" /workspace/test-bins/; \
    done; \
    ls -la /workspace/test-bins/
# -----------------------------------------------------------------------------
# Stage 4: runtime - minimal Debian image carrying the release binary plus
# the pre-built test binaries. `entrypoint.sh` dispatches by MRP_MODE.
# -----------------------------------------------------------------------------
FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
    libpq5 ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 1000 --home /var/lib/mrp --create-home mrp \
    && mkdir -p /var/lib/mrp /opt/mrp/tests \
    && chown -R mrp:mrp /var/lib/mrp /opt/mrp
WORKDIR /opt/mrp
COPY --from=builder /workspace/target/release/mrp-api /usr/local/bin/mrp-api
COPY --from=builder /workspace/test-bins/ /opt/mrp/tests/
COPY --from=builder /workspace/migrations /opt/mrp/migrations
COPY entrypoint.sh /usr/local/bin/entrypoint.sh
# Bake safe defaults into the image per the Aquila credential-handling rule:
# `.env.example` is the single source of truth, and the build copies it to
# `.env` so the container boots with valid credentials even when no host
# `.env` is supplied. `entrypoint.sh` sources this file before launching the
# API.
COPY .env.example /opt/mrp/.env
RUN chmod +x /usr/local/bin/entrypoint.sh /opt/mrp/tests/* /usr/local/bin/mrp-api \
    && chown mrp:mrp /opt/mrp/.env
USER mrp
EXPOSE 3000
ENV MRP_MODE=server \
    RUST_BACKTRACE=1
HEALTHCHECK --interval=15s --timeout=5s --start-period=10s --retries=5 \
    CMD curl -fsS http://127.0.0.1:3000/healthz || exit 1
ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]