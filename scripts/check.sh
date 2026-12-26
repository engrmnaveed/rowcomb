#!/usr/bin/env bash
# Everything a change must pass. GitHub runs this same file on macOS, Linux and Windows, so green here means green there,
# except for what differs between the systems.
set -euo pipefail
cd "$(dirname "$0")/.."

step() { printf '\n== %s\n' "$1"; }

step "Format"
cargo fmt --all --check
step "Lint"
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
step "Tests, and the rules of the architecture"
# One failure must not hide the others.
cargo test --workspace --locked --no-fail-fast
step "Tests with real databases"
# A Docker on Windows may only run Windows containers, and those servers don't come as such.
if [ "$(docker info --format '{{.OSType}}' 2>/dev/null)" = linux ]; then
  cargo test --workspace --locked --no-fail-fast -- --ignored with_docker
elif [ -n "${NEEDS_DOCKER:-}" ]; then
  echo "Docker isn't running, and here it has to" >&2
  exit 1
else
  echo "Left out, because no Docker with Linux containers is running. GitHub runs them on Linux."
fi
step "Limits"
cargo test --release --locked -p rowcomb --test limits -- --ignored --nocapture
printf '\nEverything passed.\n'
