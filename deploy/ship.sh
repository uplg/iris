#!/usr/bin/env bash
# Deploy Iris to a host that builds nothing: the image is cross-built here
# (linux/amd64 by default, see the Dockerfile) and sent with
# docker save | docker load.
#
#   deploy/ship.sh <ssh-host> [remote-dir]      # remote-dir defaults to iris
#   IRIS_DEPLOY_HOST=<ssh-host> deploy/ship.sh
#
# IRIS_DEPLOY_PLATFORM picks another architecture (linux/arm64). On the host,
# <remote-dir> holds docker-compose.yml, remote.yml (the override, image tag
# baked in), .env and config/ (config.toml, providers.toml): the last two are
# the host's own, written by hand, never sent from here.
#
# The web bundle is stamped with the commit, so tabs already open see the
# deploy and reload. The image that was running stays on the host as the way
# back: its tag in remote.yml, then the same `docker compose up`. A migration
# is not undone by that: copy the database first when a release carries one.
set -euo pipefail

host="${1:-${IRIS_DEPLOY_HOST:-}}"
dir="${2:-iris}"
platform="${IRIS_DEPLOY_PLATFORM:-linux/amd64}"
[ -n "$host" ] || { echo "usage: deploy/ship.sh <ssh-host> [remote-dir] (or set IRIS_DEPLOY_HOST)" >&2; exit 1; }
cd "$(dirname "${BASH_SOURCE[0]}")/.."

[ -z "$(git status --porcelain)" ] || { echo "uncommitted changes: commit before deploying" >&2; exit 1; }
tag="$(git rev-parse --short=12 HEAD)"
# Rootless Docker listens on the user's own socket.
remote_docker='s=/run/user/$(id -u)/docker.sock; [ -S "$s" ] && export DOCKER_HOST=unix://$s'

ssh "$host" "test -s $dir/.env && test -s $dir/config/config.toml" \
  || { echo "$dir/.env or $dir/config/config.toml is missing on the host" >&2; exit 1; }

docker buildx build --platform "$platform" --build-arg "IRIS_WEB_BUILD_ID=$tag" -t "iris:$tag" --load .

echo "shipping iris:$tag"
docker save "iris:$tag" | gzip -1 | ssh "$host" "$remote_docker; gunzip | docker load -q"
scp -q docker-compose.yml "$host:$dir/docker-compose.yml"
sed "s/\${IRIS_TAG:-local}/$tag/" deploy/remote.yml | ssh "$host" "cat > $dir/remote.yml"

ssh "$host" "$remote_docker; cd $dir \
  && before=\$(docker compose -p iris images -q iris 2>/dev/null | head -1) \
  && docker compose -p iris -f docker-compose.yml -f remote.yml up -d --no-build --pull never --wait iris \
  && now=\$(docker compose -p iris images -q iris | head -1) \
  && docker image ls iris -q --no-trunc | sort -u | grep -v -e \"\$now\" -e \"\${before:-none}\" | xargs -r docker image rm -f >/dev/null \
  && curl -fsS --retry 10 --retry-delay 1 --retry-all-errors \"http://\$(docker compose -p iris port iris 8080)/api/health\" >/dev/null"
echo "iris:$tag is live"
