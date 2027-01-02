#!/bin/sh
# Publishes the parts of Rowcomb on crates.io, each after those it needs. What is there already is left out, so it can be run again.
#
#   CARGO_REGISTRY_TOKEN=… scripts/crates.sh
#
# A version on crates.io can never be replaced. So this only runs for a release, in .github/workflows/crates.yml.
# crates.io takes five new names at once and then one every ten minutes. The very first time, this takes about half an hour.
set -eu
cd "$(dirname "$0")/.."

[ -n "${CARGO_REGISTRY_TOKEN:-}" ] || { echo "Nothing was published: CARGO_REGISTRY_TOKEN is missing. CONTRIBUTING.md says where it belongs." >&2; exit 1; }
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
said=$(mktemp)
trap 'rm -f "$said"' EXIT

for part in rowcomb-reach rowcomb-drivers rowcomb-guard rowcomb-memory rowcomb-app rowcomb-serve rowcomb; do
    if curl -fsS "https://index.crates.io/ro/wc/$part" 2>/dev/null | grep -qF "\"vers\":\"$version\""; then
        echo "$part $version is there already"
        continue
    fi
    tries=1
    # Each was built from its package before, without the token. Building here would hand the token to the build of every dependency.
    until cargo publish --locked --no-verify -p "$part" 2>"$said"; do
        cat "$said" >&2
        # Only "too many at once" gets better by waiting.
        if ! grep -q "429" "$said" || [ "$tries" -ge 4 ]; then
            echo "$part $version wasn't published" >&2
            exit 1
        fi
        tries=$((tries + 1))
        echo "crates.io wants a pause. $part is tried again in ten minutes"
        sleep "${ROWCOMB_PAUSE:-610}"
    done
    echo "$part $version is published"
done
