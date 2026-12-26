#!/usr/bin/env bash
# Tries an installed Rowcomb the way somebody would on their first day. Usage: scripts/try.sh <rowcomb>
set -euo pipefail
rowcomb=$1
work=$(mktemp -d)
export ROWCOMB_HOME="$work/home"
# The page's server would go on for ten minutes.
export ROWCOMB_IDLE=5
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/orchard/.git"
cd "$work/orchard"
expect() {
  if [[ $1 != *"$2"* ]]; then
    printf 'This was expected:\n%s\nand this came:\n%s\n' "$2" "$1" >&2
    exit 1
  fi
}

expect "$("$rowcomb" --version)" "rowcomb "
printf 'DATABASE_URL=postgres://ann:s3cret@db.orchard.example/orchard\n' >.env
list=$("$rowcomb" list)
expect "$list" '"name":"orchard"'
expect "$list" '"treated_as_production":true'
if [[ $list == *s3cret* ]]; then echo "The password is in the answer" >&2; exit 1; fi
said=$(printf '%s' '{"hook_event_name":"PreToolUse","tool_name":"Bash","cwd":".","tool_input":{"command":"psql -h db.orchard.example orchard -c \"drop table trees\""}}' | "$rowcomb" guard --event)
expect "$said" '"permissionDecision":"deny"'
# The page starts, and lets nobody in without its link.
before=$SECONDS
link=$("$rowcomb" page --link | sed 's/.*"url":"\([^"]*\)".*/\1/')
expect "$link" "http://127.0.0.1:"
if ((SECONDS - before > 40)); then echo "The link came only after $((SECONDS - before)) seconds" >&2; exit 1; fi
base=${link%/open/*}
[ "$(curl -s -o /dev/null -w '%{http_code}' "$base/")" = 403 ]
expect "$(curl -s -L -c "$work/jar" "$link")" 'src="/app.js"'
echo "It works here: $("$rowcomb" --version), $(uname -sm)"
