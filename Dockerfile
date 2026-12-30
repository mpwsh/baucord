# Keep in sync with rust-toolchain.toml. The chef image ships rustup,
# so copying rust-toolchain.toml below makes a mismatch self-correct
# (rustup fetches the pinned version) instead of silently building
# with whatever the tag says.
ARG RUST_VERSION=1.100.1
# Debian 13 (trixie), like the runtime image below: builder and runtime
# share one glibc (2.41), so nothing built here asks for more than the
# runtime has. Debian 13 since 1.7.0: ONNX
# Runtime, linked in for transcripts, needs glibc 2.38 (its
# `__isoc23_strtol` family), which Debian 12's 2.36 lacks. The builder
# also needs OpenSSL's headers: ort's build script downloads ONNX
# Runtime over native TLS (this image has them).
FROM lukemathwalker/cargo-chef:latest-rust-${RUST_VERSION}-trixie AS chef
WORKDIR /app

# ── Plan: dependency recipe from the manifests only ─────────────────────
# The whole workspace is copied so Cargo.lock resolves exactly as it
# does on a developer machine (that is what lets --locked hold below);
# only the server's dependency graph is ever *compiled*, so ffmpeg,
# pipewire and slint never enter this image (libopus does: the
# recorder).
FROM chef AS planner
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates crates
COPY third_party third_party
RUN cargo chef prepare --recipe-path recipe.json

# ── Build ───────────────────────────────────────────────────────────────
FROM chef AS builder
# The recorder (1.5) decodes voice with libopus, which builds with
# cmake (the gateway's image does the same).
RUN apt-get update && apt-get install -y --no-install-recommends cmake && rm -rf /var/lib/apt/lists/*
COPY rust-toolchain.toml ./
# Cargo resolves every [patch] path in the workspace, so the vendored
# crates must be present even though the server doesn't build them.
COPY third_party third_party
COPY --from=planner /app/recipe.json recipe.json
# Dependencies: the cached layer. `deploy` = release + stripped symbols
# (see the workspace profiles), the same profile the desktop ships with.
RUN cargo chef cook --profile deploy --package server --bin server --features transcribe --recipe-path recipe.json
COPY Cargo.toml Cargo.lock ./
COPY crates crates
# --locked: Cargo.lock is authoritative; a manifest/lock drift fails the
# build here rather than resolving something new inside the container.
RUN cargo build --profile deploy --locked --package server --bin server --features transcribe

# ── Runtime ─────────────────────────────────────────────────────────────
# Distroless: glibc + CA certs, no shell, no package manager. The server
# speaks TLS in pure Rust (rustls; OpenSSL is only the builder's, for
# ort's download) and links ONNX Runtime statically, which wants the C++
# runtime: `cc` has both. The builder is Debian 13 (glibc 2.41) and so
# is this base — no glibc drift; docker.yaml starts the image once
# before it pushes it.
# uid 10000 matches setup.sh's chown of ./data/baucord.
FROM gcr.io/distroless/cc-debian13
# /app is owned by the runtime uid (no shell here, so ownership comes
# from --chown; WORKDIR would create it root-owned, hence it follows
# the COPY). With `logging.file: ""` in the container config nothing
# is written there anyway; this keeps the default config working too.
COPY --from=builder --chown=10000:10000 /app/target/deploy/server /app/server
WORKDIR /app
USER 10000
# Transcripts (recording.transcribe, 1.7.0): the speech models are
# downloaded here the first time (about 670 MB), into the mounted data
# folder, so they survive an update. ONNX Runtime is linked into the
# binary; the build downloads it (ort's prebuilt library).
ENV RAMBLE_MODELS_DIR=/app/data/models
EXPOSE 51000/udp
# Docker sends SIGTERM to PID 1; the server closes every session with a
# reason so clients reconnect in ~2 s instead of waiting out the idle
# timeout. The close frames leave first (up to 0.5 s), then the database
# queue is written, for at most 6 s: Docker's default 10 s
# `stop_grace_period` covers it.
STOPSIGNAL SIGTERM
ENTRYPOINT ["/app/server"]
