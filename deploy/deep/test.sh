#!/bin/sh
# Pass a directory containing one architecture's archive and the CI-only filter.
set -eu
dist=$(CDPATH='' cd -- "${1:-dist}" && pwd)
volume=$(docker volume create)
trap 'docker volume rm "$volume" >/dev/null' EXIT
docker run --rm --network none -v "$volume:/data" debian:bookworm-slim sh -c 'mkdir /data/work && chown 1000:1000 /data/work'
run() {
    docker run --rm --user 1000:1000 -v "$volume:/data" -v "$dist:/dist:ro" \
        -v "$PWD:/src:ro" -w /data/work "$@" debian:bookworm-slim sh /src/deploy/deep/smoke.sh
}
run -e STAGE=prepare
run -e STAGE=test --network none
run -e STAGE=small
