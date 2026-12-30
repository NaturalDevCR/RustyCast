#!/bin/sh
# Packs a finished build for a release: sh deploy/package.sh target/release/rustycast x86_64 dist
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
install -m 755 "$1" "$dir/rustycast"
install -m 755 "$root/deploy/linux/install.sh" "$root/deploy/linux/migrate.py" "$dir/"
install -m 644 "$root/deploy/linux/rustycast.service" "$root/deploy/linux/transfer.py" \
  "$root/deploy/linux/rustycast-migrate.socket" "$root/deploy/linux/rustycast-migrate@.service" \
  "$root/deploy/linux/rustycast-sync.service" "$root/LICENSE" "$root/THIRD-PARTY.md" \
  "$root/THIRD-PARTY-LICENSES.txt" "$dir/"
mkdir -p "$3"
tar -C "$dir" -czf "$3/rustycast-linux-$2.tar.gz" .
