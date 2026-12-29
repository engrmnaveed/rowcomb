#!/usr/bin/env bash
# Fetches DuckDB's own program for the tests whose names begin with `with_duckdb`, into target/duckdb. That is about 20 MB, once.
# Its address and its sum are those that Rowcomb itself has, so the tests run with exactly what users get.
set -euo pipefail
cd "$(dirname "$0")/.."

to=target/duckdb
case "$(uname -s)" in
  Darwin) system=osx; end= ;;
  Linux) system=linux; end= ;;
  *) system=windows; end=.exe ;;
esac
case "$(uname -m)" in arm64 | aarch64) chip=arm64 ;; *) chip=amd64 ;; esac
libc=
if [ "$system" = linux ] && [ ! -e /lib64/ld-linux-x86-64.so.2 ] && [ ! -e /lib/ld-linux-aarch64.so.1 ]; then libc=-musl; fi
file=duckdb-cli-$system-$chip$libc.tar.gz
source=crates/rowcomb-app/src/addons.rs
version=$(sed -n 's/^const DUCKDB: &str = "\(.*\)";/\1/p' "$source")
sum=$(grep -F "\"$file\"" "$source" | grep -oE '[0-9a-f]{64}')

if [ -x "$to/duckdb$end" ] && [ "$(cat "$to/version" 2>/dev/null)" = "$version $file" ]; then exit 0; fi
echo "Fetching DuckDB $version for the tests: $file"
mkdir -p "$to"
[ -f "$to/$file" ] || curl -fsSL --proto '=https' -o "$to/$file" "https://github.com/duckdb/duckdb/releases/download/v$version/$file"
if command -v sha256sum >/dev/null; then is=$(sha256sum "$to/$file"); else is=$(shasum -a 256 "$to/$file"); fi
if [ "${is%% *}" != "$sum" ]; then
  echo "$to/$file isn't the package that Rowcomb expects" >&2
  rm -f "$to/$file"
  exit 1
fi
# With a path that begins with a drive, tar would look for another computer.
(cd "$to" && tar -xzf "$file")
echo "$version $file" >"$to/version"
