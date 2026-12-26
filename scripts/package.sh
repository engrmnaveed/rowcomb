#!/usr/bin/env bash
# Builds Rowcomb for one system and packs it: the program, its licence, and the licences of everything that is in it.
# Usage: scripts/package.sh <target> [folder]
set -euo pipefail
cd "$(dirname "$0")/.."
target=$1
to=${2:-packages}
mkdir -p "$to"
to=$(cd "$to" && pwd)

case $target in
  # No Windows has to have Visual C++'s library installed for it.
  *windows*) export RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=+crt-static" ;;
esac
cargo build --release --locked --target "$target" -p rowcomb

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/rowcomb"
cp LICENSE README.md "$work/rowcomb/"
if command -v python3 >/dev/null; then python=python3; else python=python; fi
"$python" scripts/notices.py "$target" >"$work/rowcomb/THIRD-PARTY.txt"
if [[ $target == *windows* ]]; then
  cp "target/$target/release/rowcomb.exe" "$work/rowcomb/"
  (cd "$work" && 7z a -bso0 "$to/rowcomb-$target.zip" rowcomb)
else
  cp "target/$target/release/rowcomb" "$work/rowcomb/"
  tar -C "$work" -czf "$to/rowcomb-$target.tar.gz" rowcomb
fi
du -h "$to"/*
