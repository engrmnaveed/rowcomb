#!/bin/sh
# Installs Rowcomb for the user who runs this, into ~/.local/bin. It needs no administrator rights, and changes no settings.
#
#   curl -fsSL https://github.com/engrmnaveed/rowcomb/releases/latest/download/install.sh | sh
#
# ROWCOMB_BIN      another folder to install into
# ROWCOMB_VERSION  another version than the newest, such as 0.1.0
# ROWCOMB_FROM     a folder with the packages, in place of downloading them
set -eu

fail() {
  echo "$1" >&2
  exit 1
}

package() {
  case "$(uname -s) $(uname -m)" in
    "Darwin arm64") echo aarch64-apple-darwin ;;
    "Darwin x86_64")
      # A terminal for Intel programs on a Mac with Apple's processor.
      if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then echo aarch64-apple-darwin; else echo x86_64-apple-darwin; fi
      ;;
    "Linux x86_64" | "Linux amd64") echo x86_64-unknown-linux-musl ;;
    "Linux aarch64" | "Linux arm64") echo aarch64-unknown-linux-musl ;;
    *) fail "There is no package for $(uname -s) on $(uname -m). It can be built from its source: https://github.com/engrmnaveed/rowcomb" ;;
  esac
}

fetch() {
  if [ -n "${ROWCOMB_FROM:-}" ]; then
    cp "$ROWCOMB_FROM/$1" "$2"
  elif command -v curl >/dev/null 2>&1; then
    curl -fsSL --proto '=https' "$address/$1" -o "$2" || fail "$address/$1 can't be downloaded"
  elif command -v wget >/dev/null 2>&1; then
    wget -q "$address/$1" -O "$2" || fail "$address/$1 can't be downloaded"
  else
    fail "This needs curl or wget"
  fi
}

sum() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d ' ' -f 1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d ' ' -f 1
  else
    fail "This needs sha256sum or shasum, to check what was downloaded"
  fi
}

# Everything is in a function, so that half of a download does nothing.
main() {
  if [ -n "${ROWCOMB_VERSION:-}" ]; then
    address="https://github.com/engrmnaveed/rowcomb/releases/download/v$ROWCOMB_VERSION"
  else
    address="https://github.com/engrmnaveed/rowcomb/releases/latest/download"
  fi
  file="rowcomb-$(package).tar.gz"
  to="${ROWCOMB_BIN:-$HOME/.local/bin}"
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  fetch "$file" "$work/$file"
  fetch SHA256SUMS "$work/SHA256SUMS"
  wanted=$(grep " $file\$" "$work/SHA256SUMS" | cut -d ' ' -f 1)
  [ -n "$wanted" ] && [ "$(sum "$work/$file")" = "$wanted" ] || fail "What was downloaded isn't what was published, so nothing was installed"
  tar -xzf "$work/$file" -C "$work"
  mkdir -p "$to"
  # In one step, also while an older version is running.
  mv "$work/rowcomb/rowcomb" "$to/.rowcomb-new"
  chmod 755 "$to/.rowcomb-new"
  mv "$to/.rowcomb-new" "$to/rowcomb"
  echo "$("$to/rowcomb" --version) is in $to"
  case ":$PATH:" in
    *":$to:"*) echo "Go to a project and run: rowcomb" ;;
    *) echo "This folder isn't on your PATH yet. Add this to your shell's settings: export PATH=\"$to:\$PATH\"" ;;
  esac
}
main
