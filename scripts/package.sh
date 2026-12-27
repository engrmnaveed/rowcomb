#!/usr/bin/env bash
# Builds Rowcomb for one system and packs it: the program, its licence, and the licences of everything that is in it.
# Usage: scripts/package.sh <target> [folder]
set -euo pipefail
cd "$(dirname "$0")/.."
target=$1
to=${2:-packages}
mkdir -p "$to"
to=$(cd "$to" && pwd)
if command -v python3 >/dev/null; then python=python3; else python=python; fi

name=rowcomb
case $target in
  # No Windows has to have Visual C++'s library installed for it.
  *windows*) export RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=+crt-static"; name=rowcomb.exe ;;
  # The oldest macOS that Rust supports on Apple's own processors.
  *apple*) export MACOSX_DEPLOYMENT_TARGET=11.0 ;;
esac
cargo build --release --locked --target "$target" -p rowcomb
program=target/$target/release/$name

# Whoever installs it may have nothing else, so nothing may be missing.
missing() { echo "The program $1" >&2; exit 1; }
case $target in
  *musl*) ! readelf -d "$program" | grep -q NEEDED || missing "needs libraries that some systems don't have" ;;
  aarch64-apple*) [ "$(lipo -archs "$program")" = arm64 ] || missing "isn't for Apple's processor" ;;
  x86_64-apple*) [ "$(lipo -archs "$program")" = x86_64 ] || missing "isn't for Intel's processor" ;;
  *windows*) ! grep -aqi 'vcruntime[0-9_]*\.dll' "$program" || missing "needs a library that some computers don't have" ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/rowcomb"
cp LICENSE README.md "$program" "$work/rowcomb/"
"$python" scripts/notices.py "$target" >"$work/rowcomb/THIRD-PARTY.txt"
if [[ $target == *windows* ]]; then
  rm -f "$to/rowcomb-$target.zip"
  (cd "$work" && "$python" -m zipfile -c rowcomb.zip rowcomb) && mv "$work/rowcomb.zip" "$to/rowcomb-$target.zip"
else
  tar -C "$work" -czf "$to/rowcomb-$target.tar.gz" rowcomb
fi
du -h "$to"/*
