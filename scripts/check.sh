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
# Only where nobody's own passwords are. GitHub throws its machines away. On Linux there is no desktop, so there is no keychain either.
if [ -n "${GITHUB_ACTIONS:-}" ] && [ "$(uname)" != Linux ]; then
  step "The system's keychain"
  cargo test --locked -p rowcomb-app --lib -- --ignored with_a_keychain
fi
step "The page"
# The built page is in the repository, so that nobody needs Node.js to build Rowcomb. It has to be what its source says.
if command -v npm >/dev/null; then
  export PLAYWRIGHT_BROWSERS_PATH=0
  (cd page && npm ci --silent --no-fund --no-audit && npm run --silent check && npm run --silent build)
  git diff --exit-code --stat -- crates/rowcomb-serve/page || {
    echo "The built page differs from its source. Commit what was just built" >&2
    exit 1
  }
  (cd page && node test/names.mjs)
elif [ -n "${NEEDS_DOCKER:-}" ]; then
  echo "Node.js isn't here, and here it has to be" >&2
  exit 1
else
  echo "Left out, because Node.js isn't installed. GitHub does it."
fi
step "Tests with DuckDB"
# About 20 MB, once. It is the very package that Rowcomb fetches for its users, with the same checksum.
scripts/duckdb.sh
cargo test --workspace --locked --no-fail-fast -- --ignored with_duckdb
step "Tests with real databases"
# A Docker on Windows may only run Windows containers, and those servers don't come as such.
if [ "$(docker info --format '{{.OSType}}' 2>/dev/null)" = linux ]; then
  cargo test --workspace --locked --no-fail-fast -- --ignored with_docker
  if command -v npm >/dev/null; then
    # With the program as people get it, because comparing a million rows takes too long without optimising.
    cargo build --release --locked -p rowcomb
    (cd page && npx playwright-core install chromium-headless-shell >/dev/null && node test/whole.mjs)
    (cd page && node test/languages.mjs)
    (cd page && node test/shapes.mjs)
    # These have no limits of time to keep, so they can run beside each other.
    (cd page && {
      node test/mouse.mjs & mouse=$!
      node test/hands.mjs & hands=$!
      node test/asking.mjs & asking=$!
      node test/changing.mjs & changing=$!
      node test/several.mjs & several=$!
      node test/documents.mjs & documents=$!
      node test/menus.mjs & menus=$!
      node test/adding.mjs & adding=$!
      node test/bring.mjs & bring=$!
      node test/forms.mjs & forms=$!
      node test/compare.mjs & compare=$!
      node test/addon.mjs & addon=$!
      failed=0
      for test in $mouse $hands $asking $changing $several $documents $menus $adding $bring $forms $compare $addon; do wait "$test" || failed=1; done
      exit $failed
    })
  fi
elif [ -n "${NEEDS_DOCKER:-}" ]; then
  echo "Docker isn't running, and here it has to" >&2
  exit 1
else
  echo "Left out, because no Docker with Linux containers is running. GitHub runs them on Linux."
fi
step "Limits"
cargo test --release --locked -p rowcomb --test limits -- --ignored --nocapture
printf '\nEverything passed.\n'
