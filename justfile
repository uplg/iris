# Iris — task runner (just). Run `just` to list recipes.
#
# `just deploy` and `just deploy-here` stamp the web bundle with the current
# git commit so already-open browser tabs detect the redeploy and reload at
# the next navigation (SvelteKit's `version`, web/vite.config.ts). `.git` is excluded from the
# Docker build context, so Vite CANNOT read the sha inside the build — it must
# be injected from the host (`deploy/ship.sh` passes it as a build arg). Plain
# `docker compose up -d --build` still works (falls back to a build timestamp).

# Where things go is not the repository's business: the ssh hosts and the
# directory the APK is served from come from `.env.deploy` (git-ignored) or
# the environment. IRIS_DEPLOY_HOST: the server. IRIS_APK_HOST, IRIS_APK_DIR:
# the static host behind the TV update channel.
set dotenv-filename := ".env.deploy"
set dotenv-load := true

# Stamp the web bundle with the short commit (empty outside a git checkout).
export IRIS_WEB_BUILD_ID := `git rev-parse --short HEAD 2>/dev/null || true`

# List recipes.
default:
    @just --list

# Deploy to a host over ssh (IRIS_DEPLOY_HOST): the image is cross-built here and shipped, the host compiles nothing.
deploy host=env("IRIS_DEPLOY_HOST", ""):
    deploy/ship.sh {{ host }}

# Rebuild + restart on this machine (build-id stamped); extra flags pass through.
deploy-here *ARGS:
    docker compose {{ ARGS }} up -d --build

# Local docker deploy (no proxy profile), build-id stamped.
# `just dev` serves on 127.0.0.1:8080; `just dev 18080` picks another host
# port (container keeps 8080 internally — only the mapping changes). The
# port mapping lives in docker-compose.dev.yml.
dev port="8080":
    IRIS_BIND_PORT={{ port }} docker compose -f docker-compose.yml -f docker-compose.dev.yml up -d --build

# Backend (Rust workspace)

# Run the dev server on :8080.
run:
    cargo run -p iris-api

# Type-check the whole workspace.
check:
    cargo check --workspace --all-targets

# Clippy on everything (zero-warning bar).
clippy:
    cargo clippy --workspace --all-targets --no-deps

# Run all workspace tests.
test:
    cargo test --workspace

# Web (bun)

# Vite dev server (proxies /api -> http://localhost:8080).
web-dev:
    cd web && bun run dev

# Production web build (SvelteKit, adapter-static → web/build).
web-build:
    cd web && bun run build

# oxlint the web app.
web-lint:
    cd web && bun run lint

# Regenerate the OpenAPI spec (Rust handlers) + the web TS types.
gen:
    cd web && bun run gen-api

# Format Rust (cargo fmt) + web (oxfmt).
fmt:
    cargo fmt --all
    cd web && bun run format

# Android TV

# Build the sideloadable release APK (R8); runs :app:openApiGenerate first.
apk:
    cd android-tv && ./gradlew :app:assembleRelease

# Build the debug APK.
apk-debug:
    cd android-tv && ./gradlew :app:assembleDebug

# The update channel is https://synthe.se/app-release.apk (a static file
# host; https://uplg.xyz/app-release.* 301s there for the clients still
# pointing at the old host). The sidecar is derived from
# `versionName` in android-tv/app/build.gradle.kts so it cannot drift from
# the APK. Both files land under a temporary name and are renamed in place,
# APK first, so the sidecar never announces a version whose APK is not
# fully there yet.

# Publish the release APK from `just apk` + its version sidecar to the update channel's host.
apk-push host=env("IRIS_APK_HOST", "") dir=env("IRIS_APK_DIR", ""):
    #!/usr/bin/env bash
    set -euo pipefail
    [ -n "{{ host }}" ] && [ -n "{{ dir }}" ] || { echo "set IRIS_APK_HOST and IRIS_APK_DIR (.env.deploy), or pass host and dir"; exit 1; }
    apk=android-tv/app/build/outputs/apk/release/app-release.apk
    [ -f "$apk" ] || { echo "no release APK at $apk - run \`just apk\` first"; exit 1; }
    version=$(sed -nE 's/^[[:space:]]*versionName = "([0-9]+\.[0-9]+\.[0-9]+)".*/\1/p' android-tv/app/build.gradle.kts)
    [ -n "$version" ] || { echo "could not read versionName from android-tv/app/build.gradle.kts"; exit 1; }
    echo "pushing $apk ($(du -h "$apk" | cut -f1)) as version $version to {{ host }}:{{ dir }}"
    scp -q "$apk" "{{ host }}:{{ dir }}/app-release.apk.tmp"
    printf '%s\n' "$version" | ssh "{{ host }}" "cat > '{{ dir }}/app-release.version.tmp' \
      && chmod 644 '{{ dir }}/app-release.apk.tmp' '{{ dir }}/app-release.version.tmp' \
      && mv '{{ dir }}/app-release.apk.tmp' '{{ dir }}/app-release.apk' \
      && mv '{{ dir }}/app-release.version.tmp' '{{ dir }}/app-release.version'"
    echo "published: $(curl -fsS https://synthe.se/app-release.version) at https://synthe.se/app-release.apk"

# Rebuild the native Media3 decoder AARs (after a media3 bump — long compile).
tv-aars:
    cd android-tv && rm -rf .ffmpeg-ext-build/media && ./scripts/build-ffmpeg-ext.sh && ./scripts/build-av1-ext.sh

# Gate

# Full local gate: clippy + tests + web lint/build + release APK.
verify: clippy test web-lint web-build apk
