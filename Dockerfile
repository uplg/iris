# syntax=docker/dockerfile:1.29
# ^ enables BuildKit cache-mounts (`--mount=type=cache`). Default with
# Docker 23+. Without this directive the cache mounts below are silently
# ignored and you're back to recompiling everything every time.

# Custom libav.js build — adds AC-3 / E-AC-3 codecs that none of the
# npm-published libav.js variants ship (Dolby licensing). The Iris client
# uses libav.js for real-time audio transcode in Tier B (Mediabunny → MSE);
# without these codecs, Dolby-audio files fall back to Tier F (server-side
# ffmpeg), defeating the point of client-side transcode.

# Cross-build: every builder stage runs on the build machine's own
# architecture (`$BUILDPLATFORM`), whatever the image is for. The wasm and the
# web bundle are the same on every architecture, the Rust stage cross-compiles,
# and only the runtime stage is the target's. `deploy/ship.sh` builds
# linux/amd64 from an Apple Silicon Mac this way, so the server compiles
# nothing; a plain `docker build` (build = target) is unchanged.
ARG EMSDK_VERSION=7.0.5
FROM --platform=$BUILDPLATFORM emscripten/emsdk:${EMSDK_VERSION} AS libav-builder
ARG EMSDK_VERSION
WORKDIR /build
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        git make python3 yasm nasm pkg-config xz-utils \
    && rm -rf /var/lib/apt/lists/*
# Clone libav.js at the version the web frontend pulled in via
# `bun install libav.js`: the library names its files by its own version
# (`libav-<version>-iris.*`), and that is the name the loader asks for.
# The one place the version is written here.
ARG LIBAVJS_REPO=https://github.com/Yahweasel/libav.js
ARG LIBAVJS_REF=v6.11.9.0.2
RUN git clone --depth 1 --branch ${LIBAVJS_REF} ${LIBAVJS_REPO} /build/libav.js
WORKDIR /build/libav.js
# Custom variant config. `mkconfig.js` must run from inside `configs/`
# because it reads `fragments/...` via relative paths. Fragments not
# present on disk (anything not under `configs/fragments/`) fall
# through to plain `--enable-<kind>=<name>` ffmpeg configure flags —
# that's how `decoder-ac3` / `decoder-eac3` / `parser-aac` get
# enabled without needing standalone fragment directories.
#
# Decoders only — no muxers / encoders / video — because the Iris
# client uses libav exclusively to decode non-WebCodecs audio
# (AC-3, E-AC-3, FLAC, PCM, DTS) into PCM samples; encoding back to
# AAC is done by `WebCodecs.AudioEncoder`, muxing by Mediabunny.
#
# `decoder-dca` is ffmpeg's native DTS Coherent Acoustics decoder.
# It handles core DTS losslessly and falls back to the core layer
# for DTS-HD MA (the extension substream is silently dropped) —
# acceptable for Tier B since we re-encode to AAC stereo/5.1 anyway.
# This pairs with mediabunny's Matroska parser, which surfaces `A_DTS`
# tracks as `dts` natively since 1.55 (it used to take a local patch).
# Without a client-side DTS decoder those files fall through to Tier F
# (server-side ffmpeg HLS), which is still functional.
RUN cd configs && node mkconfig.js iris \
    '["avformat","avcodec","avfilter","swresample","audio-filters","parser-aac","parser-ac3","parser-dca","decoder-ac3","decoder-eac3","decoder-flac","decoder-dca","decoder-pcm_s16le","decoder-pcm_s24le","decoder-pcm_s32le","decoder-pcm_f32le"]'
# The cache id carries the emsdk version: objects compiled by another
# toolchain must not be relinked by this one.
RUN --mount=type=cache,id=libav-build-emsdk-${EMSDK_VERSION},target=/build/libav.js/build,sharing=locked \
    make build-iris -j"$(nproc)" \
    && mkdir /libav-iris \
    && cp dist/libav-*-iris.wasm.wasm dist/libav-*-iris.wasm.mjs dist/libav-*-iris.wasm.js /libav-iris/

# Frontend build (bun + Vite)
FROM --platform=$BUILDPLATFORM oven/bun:1.5.0 AS web-builder
WORKDIR /app
# A bun workspace: the root lockfile and every member's manifest before
# installing. No dependency is patched today; if `patchedDependencies` comes
# back, `COPY patches ./patches` goes here too (bun resolves the patch files
# during `install`).
COPY package.json bun.lock ./
COPY web/package.json ./web/
COPY packages/iris-core/package.json ./packages/iris-core/
COPY packages/iris-api/package.json ./packages/iris-api/
# Bun and Svelte strip the types themselves: the bundle needs no TypeScript.
# SvelteKit only checks the tsconfig with it when it is installed, through an
# API that crashes under Bun (oven-sh/bun#39747), so it leaves the image.
RUN --mount=type=cache,target=/root/.bun/install/cache,sharing=locked \
    bun install --frozen-lockfile \
    && rm -r node_modules/.bun/typescript@*
COPY packages/ ./packages/
COPY web/ ./web/
WORKDIR /app/web
# Drop the iris-variant WASM into static/ so SvelteKit copies it into build.
# (The npm-package libav.js wasm files in static/libavjs/ stay as the
# fallback when the iris variant isn't present.)
COPY --from=libav-builder /libav-iris/ static/libavjs/
# Per-deploy build id baked into the bundle + emitted to _app/version.json so
# already-open tabs can detect a redeploy and offer a reload. `.git` is excluded
# from the build context, so Vite can't read the sha itself — pass it as a build
# arg (e.g. `--build-arg IRIS_WEB_BUILD_ID=$(git rev-parse --short HEAD)`). If
# left empty, Vite falls back to a build timestamp (still unique per build, so a
# deploy is still detected). The ARG also busts the build cache when it changes,
# forcing version.json to regenerate.
ARG IRIS_WEB_BUILD_ID=""
ENV IRIS_WEB_BUILD_ID=${IRIS_WEB_BUILD_ID}
RUN --mount=type=cache,target=/root/.bun/install/cache,sharing=locked \
    bun run build

# Rust workspace build. `cargo chef cook` compiles the dependency tree from a
# manifest-only recipe into a real image LAYER, so editing a `.rs` file leaves
# it untouched. This replaces the previous `--mount=type=cache` on /app/target:
# the two are mutually exclusive (a cache mount would shadow the cooked layer),
# and the trade is deliberate — a workspace-crate edit loses incremental reuse
# and recompiles its dependents, but cold and off-host builds gain a layer that
# survives `builder prune` and travels via `--cache-from`. The registry / git
# mounts stay: they hold downloaded sources, not build output.
#
# The chef base must stay on trixie — the runtime stage's glibc note depends
# on that pairing. Docker Hub can lag Rust point releases: rustup installs the
# toolchain `rust-toolchain.toml` names into its own cached layer, before any
# source is copied, so the base tag only has to follow once one exists.
#
# `--bin iris` on `cook` mirrors the final build, so cook doesn't also compile
# every crate's dev-dependencies. `migrations/` lands in the app layer only:
# `iris-db` embeds it via `sqlx::migrate!`, so it must invalidate that layer
# and must not invalidate the deps layer.
#
# Cross-compiling: `/triple` names the Rust target, and `/cross.env` (empty on
# a native build, sourced by every cargo step) points cargo and the `cc` crate
# at the target's C toolchain: aws-lc, ring and the bundled SQLite compile C.
FROM --platform=$BUILDPLATFORM lukemathwalker/cargo-chef:0.1.79-rust-1.101.0-trixie AS chef
ARG BUILDARCH
ARG TARGETARCH
WORKDIR /app
ENV CARGO_TERM_COLOR=never
RUN set -eu; \
    case "$TARGETARCH" in \
        amd64) triple=x86_64-unknown-linux-gnu; gnu=x86-64-linux-gnu; prefix=x86_64-linux-gnu; cross=amd64 ;; \
        arm64) triple=aarch64-unknown-linux-gnu; gnu=aarch64-linux-gnu; prefix=aarch64-linux-gnu; cross=arm64 ;; \
        *) echo "no Rust target for $TARGETARCH" >&2; exit 1 ;; \
    esac; \
    echo "$triple" > /triple; \
    : > /cross.env; \
    if [ "$TARGETARCH" != "$BUILDARCH" ]; then \
        apt-get update; \
        apt-get install -y --no-install-recommends "gcc-$gnu" "g++-$gnu" "libc6-dev-$cross-cross"; \
        rm -rf /var/lib/apt/lists/*; \
        lower="$(echo "$triple" | tr - _)"; \
        upper="$(echo "$lower" | tr a-z A-Z)"; \
        printf 'export CARGO_TARGET_%s_LINKER=%s-gcc CC_%s=%s-gcc CXX_%s=%s-g++ AR_%s=%s-ar\n' \
            "$upper" "$prefix" "$lower" "$prefix" "$lower" "$prefix" "$lower" "$prefix" > /cross.env; \
    fi
COPY rust-toolchain.toml ./
RUN rustup toolchain install && rustup target add "$(cat /triple)" && cargo --version

FROM chef AS planner
COPY rust-toolchain.toml Cargo.toml Cargo.lock* ./
COPY crates ./crates
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS rust-builder
COPY rust-toolchain.toml ./
COPY --from=planner /app/recipe.json ./recipe.json
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    . /cross.env \
    && cargo chef cook --release --target "$(cat /triple)" --bin iris --recipe-path recipe.json
COPY Cargo.toml Cargo.lock* CHANGELOG.md ./
COPY crates ./crates
COPY migrations ./migrations
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    . /cross.env \
    && cargo build --release --target "$(cat /triple)" --bin iris \
    && cp "/app/target/$(cat /triple)/release/iris" /iris

# Runtime — Chainguard Wolfi (glibc)
#
# glibc (2.43) just like Debian, so the prebuilt glibc shaka-packager binary
# and the glibc Rust binary (built above on rust 1.101.0 / trixie glibc 2.41 —
# older, so it runs fine on Wolfi's newer 2.43) work UNCHANGED. NOT Alpine:
# musl would break the prebuilt shaka binary and hurt librqbit's allocation-
# heavy throughput. Codec parity re-verified on ffmpeg 9.0.1 (2026-09-08):
# Wolfi's build ships every decoder / demuxer / encoder / bsf Iris uses
# server-side (h264/hevc/vp9/av1+dav1d, aac/ac3/eac3/dts/flac/opus/truehd,
# libx264/libx265 + the native AAC encoder, mkv/mp4/ts/avi demux, hls/mp4
# mux, ass/pgs/srt/webvtt, filter_units). It is built WITHOUT libzimg, so
# there is no `zscale`: the remuxer's HDR → SDR flatten rides on swscale's
# own colour management instead (`transcode_video_filter` in `remuxer.rs`).
#
# Why Wolfi over debian:trixie-slim (measured on arm64, runtime layers only):
#   image size  750 MB → 298 MB   ·   CVEs  261 (11 crit / 39 high) → 0
#
# The `iris-data` named volume is host-side and untouched by swapping the
# base; the process runs as uid 1001 — the same uid the old Debian `iris`
# user wrote prod data with — so it keeps full read/write on existing data.
FROM cgr.dev/chainguard/wolfi-base AS runtime
ARG TARGETARCH
# `apk` here is Wolfi's package manager — glibc packages, NOT Alpine's musl.
# `ffmpeg-9.1` is Wolfi's versioned package (it provides the bare `ffmpeg`
# name too, which is what a plain `apk add ffmpeg` resolves to today); naming
# it keeps the line from silently jumping majors on the next rebuild.
RUN apk add --no-cache ca-certificates-bundle ffmpeg-9.1 tini curl

ARG SHAKA_VERSION=v3.9.3
RUN set -eux; \
    case "${TARGETARCH}" in \
        amd64) shaka_arch=x64 ;; \
        arm64) shaka_arch=arm64 ;; \
        *) echo "unsupported arch: ${TARGETARCH}" >&2; exit 1 ;; \
    esac; \
    # wolfi-base has no /usr/local/bin (Debian does) — create it before curl.
    mkdir -p /usr/local/bin; \
    curl -fsSL -o /usr/local/bin/packager \
        "https://github.com/shaka-project/shaka-packager/releases/download/${SHAKA_VERSION}/packager-linux-${shaka_arch}"; \
    chmod +x /usr/local/bin/packager; \
    /usr/local/bin/packager --version | head -1; \
    apk del curl

# Run as a non-root numeric UID (Chainguard-idiomatic — no passwd entry
# needed). uid 1001 is the SAME uid the previous Debian `iris` user wrote
# the `iris-data` volume with, so existing prod files (owned 1001) stay
# read/write across the migration — verified against a live volume.
WORKDIR /srv/iris
RUN mkdir -p /srv/iris/web /srv/iris/config /data /data/downloads \
    && chown -R 1001:1001 /srv/iris /data

COPY --from=rust-builder /iris /usr/local/bin/iris
COPY --from=web-builder /app/web/build /srv/iris/web
COPY config/config.toml.example /srv/iris/config/config.toml.example
COPY config/providers.toml.example /srv/iris/config/providers.toml.example

USER 1001:1001
ENV HOME=/srv/iris
ENV IRIS_CONFIG=/srv/iris/config/config.toml
EXPOSE 8080
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/iris"]
