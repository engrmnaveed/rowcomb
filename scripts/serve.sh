#!/bin/sh
# Lays out packages/ like GitHub's release addresses and serves it, for scripts/check-install.sh and scripts/check-install.ps1.
#
#   scripts/serve.sh 8000
set -eu
cd "$(dirname "$0")/.."
port=${1:-8000}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
site=$(mktemp -d)
mkdir -p "$site/latest/download" "$site/download/v$version" "$site/damaged/latest/download"
cp install.sh install.ps1 "$site/"
(
    cd packages
    if command -v sha256sum >/dev/null; then sha256sum rowcomb-*; else shasum -a 256 rowcomb-*; fi
) >"$site/latest/download/SHA256SUMS"
cp packages/rowcomb-* "$site/latest/download/"
cp "$site"/latest/download/* "$site/download/v$version/"
cp "$site"/latest/download/* "$site/damaged/latest/download/"
for f in "$site"/damaged/latest/download/rowcomb-*; do printf 'x' >>"$f"; done
exec "$(command -v python3 || command -v python)" -m http.server "$port" --bind 127.0.0.1 --directory "$site"
