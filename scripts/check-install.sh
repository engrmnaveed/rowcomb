#!/bin/sh
# Tries the installer the way people use it, with the packages in dist/ served from this computer.
#
#   scripts/check-install.sh http://127.0.0.1:8000 [curl or wget]
#
# The address must serve install.sh, latest/download/ and download/vVERSION/.
set -eu
from=${1:?Where are the packages served?}
with=${2:-curl}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Only the chosen downloader can be found, as on a computer that has just that one.
mkdir "$work/bin"
for t in sh env uname sysctl mktemp mkdir rm cp mv chmod cat cut grep sed tail tar gzip dirname sha256sum shasum perl printf ln ls cksum readlink wc date sleep tr stty "$with"; do
    p=$(command -v "$t" 2>/dev/null) || continue
    case "$p" in /*) ln -s "$p" "$work/bin/$t" ;; esac
done

ok() { printf '  ok    %s\n' "$1"; }
bad() {
    printf '  FAIL  %s\n' "$1"
    [ -z "${out:-}" ] || printf '%s\n' "$out"
    exit 1
}
fetch() {
    if [ "$with" = curl ]; then curl -fsSL "$1"; else wget -qO- "$1"; fi
}
# Runs the installer from a pipe with a clean home folder. $1 is the shell the user has, and the rest are options.
run() {
    shell=$1
    shift
    fetch "$from/install.sh" |
        env -i HOME="$home" SHELL="$shell" PATH="${path:-$work/bin}" ROWCOMB_FROM="${source:-$from}" ROWCOMB_SHOW="${show:-}" sh -s -- "$@" 2>&1
}
fresh() {
    home=$work/home-$1
    mkdir "$home"
    path=$work/bin
    source=$from
}

printf 'With %s, on %s\n' "$with" "$(uname -sm)"
for shell in zsh bash fish sh; do
    fresh "$shell"
    printf 'alias keep=me' >"$home/.bashrc"
    cp "$home/.bashrc" "$home/.zshrc"
    out=$(run "/bin/$shell") || bad "$shell: install"
    [ "$("$home/.local/bin/rowcomb" --version | cut -d ' ' -f 1)" = rowcomb ] || bad "$shell: the program runs"
    [ "$("$home/.local/bin/rwc" --version)" = "$("$home/.local/bin/rowcomb" --version)" ] || bad "$shell: the short name runs it too"
    out=$(run "/bin/$shell") || bad "$shell: a second time, as an update"
    count=$(cat "$home"/.zshrc "$home"/.bashrc "$home"/.profile "$home"/.config/fish/conf.d/rowcomb.fish 2>/dev/null | grep -c 'Rowcomb installer')
    [ "$shell" = bash ] && lines=2 || lines=1
    [ "$count" = "$lines" ] || bad "$shell: PATH is set once, not $count times"
    [ "$(find "$home/.local/bin" -type f | wc -l | tr -d ' ')" = 1 ] || bad "$shell: nothing is left behind"
    if command -v "$shell" >/dev/null; then
        case "$shell" in zsh | bash | fish) start=-ic ;; *) start=-lc ;; esac
        found=$(env -i HOME="$home" PATH=/usr/bin:/bin TERM=dumb "$(command -v "$shell")" "$start" 'command -v rowcomb' 2>/dev/null || :)
        [ "$found" = "$home/.local/bin/rowcomb" ] || bad "$shell: a new terminal finds it, but got '$found'"
    fi
    mkdir -p "$home/.local/state/rowcomb/checkpoints" "$home/.local/state/rowcomb/addons/duckdb-2.0.1" "$home/.config/rowcomb"
    echo x >"$home/.local/state/rowcomb/checkpoints/one"
    echo x >"$home/.config/rowcomb/labels.json"
    echo x >"$home/.config/rowcomb/asked.json"
    out=$(run "/bin/$shell" --uninstall) || bad "$shell: uninstall"
    [ -f "$home/.local/state/rowcomb/checkpoints/one" ] && [ -f "$home/.config/rowcomb/labels.json" ] || bad "$shell: what the user has stays"
    [ ! -e "$home/.local/state/rowcomb/addons" ] || bad "$shell: add-ons go with it"
    [ ! -e "$home/.config/rowcomb/asked.json" ] || bad "$shell: whoever installs it again is asked again"
    case "$out" in *"copies of your data"*"labels and connections"*) ;; *) bad "$shell: it says what is still there" ;; esac
    [ ! -e "$home/.local/bin/rowcomb" ] && [ ! -L "$home/.local/bin/rwc" ] || bad "$shell: the program is gone"
    case "$shell" in
        zsh | bash) [ "$(cat "$home/.${shell}rc")" = 'alias keep=me' ] || bad "$shell: the user's own lines stay" ;;
    esac
    ! grep -rq Rowcomb "$home" || bad "$shell: no trace is left"
    ok "$shell: install, update, start, uninstall"
done

fresh open
out=$(run /bin/zsh) || bad "install before a page is opened"
mkdir -p "$home/orchard/.git"
page=$(cd "$home/orchard" && env -i HOME="$home" PATH=/usr/bin:/bin "$home/.local/bin/rowcomb" page --link) || bad "a page can be opened"
[ -n "$(ls "$home/.local/state/rowcomb/serve")" ] || bad "its server leaves a note: $page"
out=$(run /bin/zsh --uninstall) || bad "uninstall while a page is open"
[ ! -e "$home/.local/state/rowcomb/serve" ] && [ ! -e "$home/.config/rowcomb" ] || bad "the page's server has ended, and nothing empty is left"
ok "a page that is still open ends as well"

fresh known
path=$home/.local/bin:$work/bin
out=$(run /bin/zsh) || bad "folder already on PATH"
[ ! -e "$home/.zshrc" ] || bad "no shell file is touched when the folder is already on PATH"
ok "leaves shell files alone when it can"

fresh shown
show=always
for look in 'install' 'update'; do
    out=$(run /bin/bash) || bad "$look with the display"
    case "$out" in *"Your computer: "*"Downloaded Rowcomb"*"Checked that"*" is ready"*rwc*) ;; *) bad "the display says what happens at the $look" ;; esac
done
case "$out" in *"you had it already"*) ;; *) bad "the display says that nothing new came" ;; esac
source=$from/damaged
if out=$(run /bin/zsh); then bad "a damaged download is refused with the display"; fi
case "$out" in *damaged*) ;; *) bad "the display says that the download is damaged" ;; esac
source=$from/nowhere
if out=$(run /bin/zsh); then bad "a missing version is refused with the display"; fi
case "$out" in *"could not be downloaded"*"Nothing on your computer was changed"*) ;; *) bad "the display says that nothing was changed" ;; esac
source=$from
out=$(run /bin/bash --uninstall) || bad "uninstall with the display"
case "$out" in *"Rowcomb is gone"*) ;; *) bad "the display says that it is gone" ;; esac
[ ! -e "$home/.local/bin/rowcomb" ] || bad "the program is gone with the display too"
! grep -rq Rowcomb "$home" || bad "no trace is left with the display either"
show=
ok "the display, from the first install to the end"

# Somebody's settings are worth more than anything that this script does.
fresh careful
mkdir "$home/dotfiles"
printf 'one=1\nodd\000byte=2\nold \351 letter\nlast=3' >"$home/dotfiles/zshrc"
cp "$home/dotfiles/zshrc" "$work/before"
ln -s dotfiles/zshrc "$home/.zshrc"
out=$(run /bin/zsh) || bad "install with odd settings"
out=$(run /bin/zsh --uninstall) || bad "uninstall with odd settings"
[ -L "$home/.zshrc" ] || bad "a link stays a link"
echo >>"$work/before"
[ "$(cksum <"$home/dotfiles/zshrc")" = "$(cksum <"$work/before")" ] || bad "every byte of the settings stays"
out=$(run /bin/zsh) || bad "install before the disk is full"
cp "$home/dotfiles/zshrc" "$work/before"
# No file can be written any more, as on a full disk.
out=$(fetch "$from/install.sh" >"$work/script" && (ulimit -f 0 && env -i HOME="$home" SHELL=/bin/zsh PATH="$path" sh "$work/script" --uninstall) 2>&1) || :
[ "$(cksum <"$home/dotfiles/zshrc")" = "$(cksum <"$work/before")" ] || bad "settings that can't be written in full stay as they are"
out=$(run /bin/zsh --uninstall) || bad "uninstall once there is room again"
ok "keeps every byte of somebody's settings"

fresh locked
echo 'mine=1' >"$home/.zshrc"
chmod 444 "$home/.zshrc"
if [ "$(id -u 2>/dev/null || echo 0)" != 0 ]; then
    out=$(run /bin/zsh) || bad "install with settings that can't be written"
    case "$out" in *"add this line"*"export PATH="*"To start"*) ;; *) bad "it says which line is missing, and goes on" ;; esac
    out=$(run /bin/zsh --uninstall) || bad "uninstall with settings that can't be written"
    ok "goes on when settings can't be written"
fi

fresh shared
printf '#!/bin/sh\n' >"$work/other"
out=$(run /bin/zsh) || bad "install beside another program"
cp "$work/other" "$home/.local/bin/other"
out=$(run /bin/zsh --uninstall) || bad "uninstall beside another program"
grep -q 'Rowcomb installer' "$home/.zshrc" || bad "other programs in the folder are still found"
case "$out" in *"other programs are in it"*) ;; *) bad "it says why the folder stays on the PATH" ;; esac
rm "$home/.local/bin/other"
out=$(run /bin/zsh --uninstall) || bad "uninstall once more"
[ ! -s "$home/.zshrc" ] || bad "the line goes when the folder is empty"
ok "leaves other programs on the PATH"

fresh elsewhere
out=$(run /bin/zsh --to "$home/my tools/") || bad "install into a folder with a slash at the end"
path="$home/my tools:$work/bin"
out=$(run /bin/zsh --to "$home/my tools/") || bad "update there"
case "$out" in *"another copy"* | *"Added"*) bad "a slash at the end makes no difference" ;; esac
if out=$(run /bin/zsh --uninstall); then bad "nothing is removed when it is somewhere else"; fi
case "$out" in *"Nothing was removed"*"my tools"*--to*) ;; *) bad "it says where it is, and how to remove it" ;; esac
"$home/my tools/rowcomb" --version >/dev/null || bad "the one that is somewhere else stays whole"
grep -q 'Rowcomb installer' "$home/.zshrc" || bad "the one that is somewhere else is still found"
out=$(run /bin/zsh --uninstall --to "$home/my tools") || bad "uninstall where it is"
! grep -q 'Rowcomb installer' "$home/.zshrc" || bad "its line goes with it"
mkdir -p "$home/src/rowcomb"
if out=$(run /bin/zsh --to "$home/src"); then bad "a folder called rowcomb is in the way"; fi
[ -z "$(ls -A "$home/src/rowcomb")" ] || bad "nothing is put into that folder"
ok "never says that it is gone while it is somewhere else"

fresh taken
printf '#!/bin/sh\necho mine\n' >"$work/bin/rwc"
chmod +x "$work/bin/rwc"
out=$(run /bin/zsh) || bad "install where rwc means something else"
[ ! -L "$home/.local/bin/rwc" ] || bad "somebody else's rwc keeps its name"
rm "$work/bin/rwc"
mkdir -p "$home/other"
printf 'mine' >"$home/other/rwc"
out=$(run /bin/zsh --to "$home/other") || bad "install beside another rwc"
out=$(run /bin/zsh --to "$home/other" --uninstall) || bad "uninstall beside another rwc"
[ "$(cat "$home/other/rwc")" = mine ] || bad "a file called rwc is never touched"
ok "leaves a rwc that belongs to something else alone"

fresh chosen
version=$("$work/home-known/.local/bin/rowcomb" --version | cut -d ' ' -f 2)
out=$(run /bin/bash --version "v$version" --to "$home/my tools") || bad "a chosen version and folder"
"$home/my tools/rowcomb" --version >/dev/null || bad "it is in the chosen folder"
ok "a chosen version and folder"

fresh damaged
source=$from/damaged
if out=$(run /bin/zsh); then bad "a damaged download is refused"; fi
case "$out" in *damaged*) ;; *) bad "it says that the download is damaged" ;; esac
[ ! -e "$home/.local/bin/rowcomb" ] && [ ! -e "$home/.zshrc" ] || bad "nothing changes after a damaged download"
ok "refuses a damaged download"

source=$from/nowhere
if out=$(run /bin/zsh); then bad "a missing version is refused"; fi
ok "says so when a version doesn't exist"

rm "$work/bin/uname"
# shellcheck disable=SC2016 # The new script expands it, not this one.
printf '#!/bin/sh\ncase "$1" in -s) echo Linux ;; -m) echo riscv64 ;; esac\n' >"$work/bin/uname"
chmod +x "$work/bin/uname"
source=$from
if out=$(run /bin/zsh); then bad "an unknown processor is refused"; fi
case "$out" in *"cargo install"*) ;; *) bad "it says what to do instead" ;; esac
ok "says what to do on other processors"
echo "The installer works with $with"
