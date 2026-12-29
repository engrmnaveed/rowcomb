#!/bin/sh
# Installs Rowcomb on macOS or Linux, or updates it.
#
#   curl -fsSL https://16xlabs.com/rowcomb | sh
#   wget -qO- https://16xlabs.com/rowcomb | sh
#
# It downloads the program for this computer from GitHub, checks it, and puts it in ~/.local/bin.
# It never needs sudo. Source: https://github.com/engrmnaveed/rowcomb/blob/main/install.sh
set -eu

usage() {
    cat <<'END'
Installs Rowcomb, or updates it to the latest version.

  --version 0.2.1   Install this version instead of the latest
  --to FOLDER       Put it here instead of ~/.local/bin
  --uninstall       Remove Rowcomb again
  --help            Show this help

Put options after "sh -s --", for example:
  curl -fsSL https://16xlabs.com/rowcomb | sh -s -- --uninstall
END
}

say() { printf '%s\n' "$*"; }
has() { command -v "$1" >/dev/null 2>&1; }

# ---- What people see ---------------------------------------------------------------------------------------------
# Someone who watches a terminal gets a display with progress. Scripts and logs get a few plain lines.

rich=false
job=
changed=false
doing=installed
set_up_display() {
    # ROWCOMB_SHOW=always is for testing the display where there is no terminal.
    if [ "${ROWCOMB_SHOW:-}" = always ] || { [ -t 1 ] && [ "${TERM:-dumb}" != dumb ]; }; then rich=true; fi
    "$rich" || return 0
    esc=$(printf '\033')
    clear="$(printf '\r')${esc}[K"
    bold='' dim='' honey='' green='' red='' off=''
    if [ -z "${NO_COLOR:-}" ]; then
        bold="${esc}[1m" off="${esc}[0m"
        case "${COLORTERM:-} ${TERM:-}" in
            truecolor* | 24bit*) honey="${esc}[38;2;245;184;61m" green="${esc}[38;2;108;180;122m" red="${esc}[38;2;224;105;107m" dim="${esc}[38;2;125;130;141m" ;;
            *256color*) honey="${esc}[38;5;214m" green="${esc}[38;5;71m" red="${esc}[38;5;167m" dim="${esc}[38;5;245m" ;;
            *) honey="${esc}[33m" green="${esc}[32m" red="${esc}[31m" dim="${esc}[2m" ;;
        esac
    fi
    # Nearly every terminal can show these. A plain Linux console can't, and some people say so in their settings.
    logo='⬢' tick='✓' cross='✗' full='━' rest='─'
    case "${TERM:-}:${LC_ALL:-${LC_CTYPE:-${LANG:-UTF-8}}}" in
        linux:*) signs=false ;;
        *[Uu][Tt][Ff]*8*) signs=true ;;
        *) signs=false ;;
    esac
    "$signs" || logo='*' tick='+' cross='x' full='#' rest='.'
    size=$({ stty size </dev/tty; } 2>/dev/null || :)
    columns=${size#* }
    case "$columns" in '' | 0 | *[!0-9]*) columns=80 ;; esac
}

# The name at the top.
heading() {
    "$rich" || return 0
    printf '\n  %s%s%s %sRowcomb%s\n  %sSee what changed in your database, and roll it back%s\n\n' \
        "$honey" "$logo" "$off" "$bold" "$off" "$dim" "$off"
}
# Something is done. $1 is for the display, with $2 in a quieter colour behind it, and $3 is the plain line, if there is one.
did() {
    if "$rich"; then
        printf '%s  %s%s%s %s%s\n' "$clear" "$green" "$tick" "$off" "$1" "${2:+  $dim$2$off}"
    elif [ -n "${3:-}" ]; then
        say "$3"
    fi
}
# Something to know. The display keeps it for the end.
note() {
    if "$rich"; then
        notes="${notes:-}  $honey!$off $1
"
    else
        say "Note: $1"
    fi
}
fail() {
    if "$rich"; then
        # Here it is a sentence of its own.
        first=$(printf '%.1s' "$1" | tr '[:lower:]' '[:upper:]')
        printf '%s  %s%s Rowcomb was not %s%s\n    %s\n' "$clear" "$red" "$cross" "$doing" "$off" "$first${1#?}" >&2
        "$changed" || printf '    %sNothing on your computer was changed.%s\n' "$dim" "$off" >&2
        printf '\n' >&2
    else
        printf 'Rowcomb was not %s: %s\n' "$doing" "$1" >&2
    fi
    exit 1
}
# A folder the way people write it.
short() {
    case "$1" in
        "$HOME"/*) printf '~%s' "${1#"$HOME"}" ;;
        *) printf '%s' "$1" ;;
    esac
}
megabytes() { printf '%s.%s' "$(($1 / 1000000))" "$(($1 / 100000 % 10))"; }

# Shows how far a download is, until the job is over. $1 is the file.
watch() {
    frame=0
    whole=
    printf '%s' "${esc}[?25l"
    while kill -0 "$job" 2>/dev/null; do
        frame=$(((frame + 1) % 10))
        if "$signs"; then
            case "$frame" in 0) turn='⠋' ;; 1) turn='⠙' ;; 2) turn='⠹' ;; 3) turn='⠸' ;; 4) turn='⠼' ;; 5) turn='⠴' ;; 6) turn='⠦' ;; 7) turn='⠧' ;; 8) turn='⠇' ;; *) turn='⠏' ;; esac
        else
            case "$((frame % 4))" in 0) turn='|' ;; 1) turn='/' ;; 2) turn='-' ;; *) turn="\\" ;; esac
        fi
        # The answer says how large the file is, and GitHub's address for it says which version this is.
        if [ -z "$whole" ]; then
            whole=$(answer '[Cc]ontent-[Ll]ength: *\([0-9][0-9]*\)')
            [ "$whole" != 0 ] || whole=
            named=${version:-$(answer '[Ll]ocation: .*\/releases\/download\/v\([0-9A-Za-z.-]*\)\/')}
        fi
        label="Downloading Rowcomb${named:+ $named}"
        now=$(($(wc -c <"$1")))
        bar=
        room=$((columns - ${#label} - 27))
        [ "$room" -le 28 ] || room=28
        if [ -n "$whole" ] && [ "$room" -ge 8 ]; then
            [ "$now" -le "$whole" ] || now=$whole
            filled=$((now * room / whole))
            i=0
            bar="  $honey"
            while [ "$i" -lt "$room" ]; do
                [ "$i" != "$filled" ] || bar=$bar$off$dim
                if [ "$i" -lt "$filled" ]; then bar=$bar$full; else bar=$bar$rest; fi
                i=$((i + 1))
            done
            bar=$bar$off
        fi
        printf '%s  %s%s%s %s%s  %s%s%s MB%s' "$clear" "$honey" "$turn" "$off" "$label" "$bar" "$dim" "$(megabytes "$now")" \
            "${whole:+ of $(megabytes "$whole")}" "$off"
        sleep 0.1 2>/dev/null || sleep 1
    done
}
# Finds something in what the server answered so far.
answer() { sed -n "s/^ *$1.*/\\1/p" "$temp/answer" 2>/dev/null | tail -n 1; }

# ---- What it does ------------------------------------------------------------------------------------------------

mark='# Added by the Rowcomb installer'

# The files a new terminal reads, for the shell in use.
profiles() {
    case "${SHELL:-}" in
        */zsh) say "${ZDOTDIR:-$HOME}/.zshrc" ;;
        */bash)
            say "$HOME/.bashrc"
            # A login shell reads only the first of these that exists.
            for f in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
                if [ -f "$f" ]; then
                    say "$f"
                    return
                fi
            done
            say "$HOME/.profile"
            ;;
        */fish) say "${XDG_CONFIG_HOME:-$HOME/.config}/fish/conf.d/rowcomb.fish" ;;
        *) say "$HOME/.profile" ;;
    esac
}

# The line for a shell's settings that makes new terminals find programs in our folder. $1 is the file.
our_line() {
    case "$to" in
        "$HOME"/*) folder="\$HOME${to#"$HOME"}" ;;
        *) folder=$to ;;
    esac
    case "$1" in
        # Older versions of fish have no command for it.
        *.fish) printf '%s' "contains -- \"$folder\" \$PATH; or set -gx PATH \"$folder\" \$PATH $mark" ;;
        *) printf '%s' "export PATH=\"$folder:\$PATH\" $mark" ;;
    esac
}
has_our_line() { [ -f "$1" ] && LC_ALL=C grep -Fqx -e "$(our_line "$1")" "$1" 2>/dev/null; }
# Does something with each line of a list, also if there are spaces in it. $1 is the list, and $2 what to do.
each() {
    old_ifs=$IFS
    IFS='
'
    set -f
    for one in $1; do
        IFS=$old_ifs
        "$2" "$one"
    done
    IFS=$old_ifs
    set +f
}

add_to_path() {
    files=
    each "$(profiles)" add_line
    [ -z "$files" ] || did 'New terminals will find it' "one line added to $files"
}
add_line() {
    if has_our_line "$1"; then return; fi
    line=$(our_line "$1")
    # Start on a new line, even if the file doesn't end with one.
    if [ -s "$1" ] && [ -n "$(tail -c 1 "$1" 2>/dev/null)" ]; then line="
$line"; fi
    if { mkdir -p "$(dirname "$1")" && printf '%s\n' "$line" >>"$1"; } 2>/dev/null; then
        "$rich" || say "Added $to to your PATH in $1"
        files="$files${files:+ and }$(short "$1")"
    else
        note "$(short "$1") can't be written to. To find Rowcomb in new terminals, add this line to it yourself: $(our_line "$1")"
    fi
}

is_it_ours() { ! has_our_line "$1" || ours=true; }

# Takes our line out of the shell's files again, and leaves everything else as it is.
remove_from_path() {
    files=
    each "$settings_files" remove_line
    [ -z "$files" ] || did 'Took our line out of your shell settings' "$files"
}
remove_line() {
    has_our_line "$1" || return 0
    # Somebody's settings are worth more than a tidy end. So the rest is written only if it is whole, and it is compared afterwards.
    rest=$(mktemp 2>/dev/null) || rest=
    exact=$(our_line "$1" | sed 's|[][\\/.*^$]|\\&|g')
    if [ -n "$rest" ] && LC_ALL=C sed "/^$exact\$/d" "$1" >"$rest" 2>/dev/null && is_the_rest "$1" "$rest"; then
        case "$1" in
            # This file is ours.
            */rowcomb.fish) if [ ! -s "$rest" ] && rm -f "$1" 2>/dev/null; then : >"$rest.done"; fi ;;
        esac
        if [ -e "$rest.done" ] || { cat "$rest" >"$1"; } 2>/dev/null; then
            if [ -e "$rest.done" ] || [ "$(cksum <"$rest")" = "$(cksum <"$1")" ]; then
                rm -f "$rest" "$rest.done"
                "$rich" || say "Cleaned $1"
                files="$files${files:+, }$(short "$1")"
                return
            fi
            note "$(short "$1") couldn't be written in full. All of it, without our line, is in $rest"
            return
        fi
    fi
    [ -z "$rest" ] || rm -f "$rest" "$rest.done"
    note "$(short "$1") couldn't be changed. It has one line of ours, which you can delete: $(our_line "$1")"
}
# Whether everything is in the second file but our lines. The last line may have got an end that it didn't have.
is_the_rest() {
    all=$(($(wc -l <"$1"))) ours=$(LC_ALL=C sed -n "/^$exact\$/p" "$1" | wc -l) left=$(($(wc -l <"$2")))
    [ "$left" = "$((all - ours))" ] || [ "$left" = "$((all - ours + 1))" ]
}

# Whether the program that is there has a command. The first version had fewer.
knows() { "$to/rowcomb" --help 2>/dev/null | grep -q "^  $1"; }

# Whether the short name in our folder is the one this script made.
short_is_ours() { [ "$(readlink "$to/rwc" 2>/dev/null || :)" = rowcomb ]; }

# Adds the short name, unless something else on this computer already uses it.
add_short_name() {
    if short_is_ours; then
        start=rwc
    elif [ -e "$to/rwc" ] || [ -L "$to/rwc" ] || has rwc; then
        note 'rwc, the short name for Rowcomb, already means something else here, so it was left alone.'
    elif ln -s rowcomb "$to/rwc" 2>/dev/null; then
        start=rwc
    fi
}

uninstall() {
    doing=removed
    # Every file that a line of ours can be in.
    settings_files="${ZDOTDIR:-$HOME}/.zshrc
$HOME/.bashrc
$HOME/.bash_profile
$HOME/.bash_login
$HOME/.profile
${XDG_CONFIG_HOME:-$HOME/.config}/fish/conf.d/rowcomb.fish"
    if [ ! -f "$to/rowcomb" ]; then
        did "Rowcomb is not in $(short "$to")" '' "Rowcomb is not in $to"
        other=$(command -v rowcomb 2>/dev/null || :)
        case "$other" in
            "$to"/*) ;;
            "${CARGO_HOME:-$HOME/.cargo}"/bin/*) elsewhere "$other" 'cargo uninstall rowcomb' ;;
            /*) elsewhere "$other" "curl -fsSL https://16xlabs.com/rowcomb | sh -s -- --uninstall --to \"$(dirname "$other")\"" ;;
        esac
    fi
    if [ -f "$to/rowcomb" ]; then
        # A page that is still open would go on without its program, and the plugin for coding agents is of no use then. If one of them
        # doesn't answer, that is no reason to stop.
        if knows 'plugin remove'; then
            "$to/rowcomb" stop </dev/null >/dev/null 2>&1 || :
            if "$rich"; then
                "$to/rowcomb" plugin remove </dev/null || :
            else
                case $("$to/rowcomb" plugin remove </dev/null 2>&1 || :) in
                    *'"removed":[]'*) ;;
                    *'"removed":'*) say 'Took its plugin out of your coding agents' ;;
                    *) say "Its plugin may still be in your coding agents. See https://github.com/engrmnaveed/rowcomb/blob/main/docs/beside-your-agent.md" ;;
                esac
            fi
        else
            note "This version can't take its plugin out of your coding agents. If you added it: https://github.com/engrmnaveed/rowcomb/blob/main/docs/beside-your-agent.md"
        fi
        changed=true
        if short_is_ours; then rm -f "$to/rwc" 2>/dev/null || :; fi
        rm -f "$to/rowcomb" "$to"/.rowcomb-new-* 2>/dev/null || fail "$to/rowcomb can't be deleted."
        did "Removed Rowcomb from $(short "$to")" '' "Removed $to/rowcomb"
    fi
    # Other programs in this folder are found by the same line.
    if [ -z "$(ls -A "$to" 2>/dev/null)" ]; then
        remove_from_path
    else
        ours=false
        each "$settings_files" is_it_ours
        ! "$ours" || did "Left $(short "$to") on your PATH" 'other programs are in it' "Left $to on your PATH, because other programs are in it"
    fi
    states=${XDG_STATE_HOME:-$HOME/.local/state}/rowcomb
    # Programs that Rowcomb has fetched for itself. Nobody else uses them, and nothing of the user's own is in there.
    [ ! -d "$states/addons" ] || ! rm -rf "$states/addons" || did 'Removed its add-ons' '' 'Removed its add-ons'
    settings=${XDG_CONFIG_HOME:-$HOME/.config}/rowcomb
    checkpoints='Your checkpoints, which are copies of your data, are still in'
    labels='Your labels and connections are still in'
    # Only a connection that somebody has added can have a password of its own.
    [ ! -f "$settings/connections.json" ] || note 'Passwords that you gave to Rowcomb are still in your keychain, under the name rowcomb.'
    if "$rich"; then
        printf '\n  %sRowcomb is gone.%s Thank you for trying it.\n' "$bold" "$off"
        [ ! -d "$states" ] || printf '  %s %s\n' "$checkpoints" "$(short "$states")"
        [ ! -d "$settings" ] || printf '  %s %s\n' "$labels" "$(short "$settings")"
        if [ -d "$states" ] || [ -d "$settings" ]; then printf '  %sIf you don'"'"'t need them any more, delete these folders.%s\n' "$dim" "$off"; fi
        if [ -n "${notes:-}" ]; then printf '\n%s' "$notes"; fi
        printf '\n'
    else
        [ ! -d "$states" ] || say "$checkpoints $states"
        [ ! -d "$settings" ] || say "$labels $settings"
    fi
}

# It is somewhere else, so nothing is touched here. $1 is where, and $2 what removes it.
elsewhere() {
    if "$rich"; then
        printf '\n  %s%s Nothing was removed.%s Rowcomb is in %s\n  To remove that one: %s\n\n' "$honey" '!' "$off" "$(short "$(dirname "$1")")" "$2"
    else
        say "Nothing was removed. Rowcomb is in $(dirname "$1"). To remove that one: $2"
    fi
    exit 1
}

# Names the download for this computer.
target() {
    os=$(uname -s)
    cpu=$(uname -m)
    # A terminal that runs under Rosetta reports an Intel processor on an Apple silicon Mac.
    if [ "$os" = Darwin ] && [ "$(sysctl -n hw.optional.arm64 2>/dev/null || :)" = 1 ]; then cpu=arm64; fi
    case "$cpu" in
        arm64 | aarch64) cpu=aarch64 ;;
        x86_64 | amd64) cpu=x86_64 ;;
        *) fail "there is no ready-made version for a $cpu processor. With Rust, you can build it: cargo install --locked --git https://github.com/engrmnaveed/rowcomb rowcomb" ;;
    esac
    case "$os" in
        Darwin) say "$cpu-apple-darwin" ;;
        Linux) say "$cpu-unknown-linux-musl" ;;
        *) fail "this command is for macOS and Linux, not for $os. For Windows, see https://github.com/engrmnaveed/rowcomb" ;;
    esac
}

# Gets a file. What the server answers goes into a file too, because that says how large the download is.
download() {
    if has curl; then
        curl -fsSL --retry 2 --connect-timeout 20 -D "$temp/answer" -o "$2" "$1"
    elif has wget; then
        if "$rich" && wget --help 2>&1 | grep -q -e --server-response; then
            wget -S -o "$temp/answer" -O "$2" "$1"
        else
            wget -q -O "$2" "$1"
        fi
    else
        fail "it needs curl or wget to download."
    fi
}
# The same with a display, if someone is watching.
download_and_show() {
    if ! "$rich"; then
        download "$1" "$2"
        return
    fi
    has curl || has wget || fail "it needs curl or wget to download."
    # So that there is something to weigh from the start.
    : >"$2"
    download "$1" "$2" 2>"$temp/trouble" &
    job=$!
    watch "$2"
    ended=0
    wait "$job" || ended=$?
    job=
    printf '%s' "$clear"
    return "$ended"
}
# Says in plain words why a download didn't work. $1 is what curl or wget said, as a number.
why_not() {
    if has curl; then unreachable=' 5 6 7 28 35 52 56 '; else unreachable=' 4 5 '; fi
    case "$unreachable" in
        *" $1 "*) say "it can't reach github.com. Are you connected to the internet?" ;;
        *)
            if [ -n "$version" ]; then
                say "version $version could not be downloaded. All versions are at https://github.com/engrmnaveed/rowcomb/releases"
            else
                say "the program could not be downloaded. Please try again in a few minutes."
            fi
            ;;
    esac
}

checksum() {
    if has sha256sum; then
        sha256sum "$1"
    else
        shasum -a 256 "$1"
    fi | cut -d ' ' -f 1
}

install() {
    target=$(target)
    file=rowcomb-$target.tar.gz
    has sha256sum || has shasum || fail "it needs sha256sum or shasum to check the download."
    [ ! -d "$to/rowcomb" ] || fail "$(short "$to") has a folder called rowcomb, where the program would go. Choose another place with --to."
    # ROWCOMB_FROM is for testing the installer before a release.
    from=${ROWCOMB_FROM:-https://github.com/engrmnaveed/rowcomb/releases}
    if [ -n "$version" ]; then from=$from/download/v$version; else from=$from/latest/download; fi

    temp=$(mktemp -d)
    new=
    trap 'if "$rich"; then printf "%s" "${esc}[?25h"; fi; rm -rf "$temp" ${new:+"$new"}' EXIT
    trap stopped HUP INT TERM

    case "$target" in
        aarch64-apple-*) computer='Mac with Apple silicon' ;;
        *-apple-*) computer='Mac with an Intel processor' ;;
        aarch64-*) computer='Linux on an ARM processor' ;;
        *) computer='Linux on an Intel or AMD processor' ;;
    esac
    did "Your computer: $computer"
    was=$("$to/rowcomb" --version 2>/dev/null || :)
    was=${was#* }

    "$rich" || say "Downloading Rowcomb ${version:-(latest version)} for $target"
    began=$(date +%s)
    ended=0
    download_and_show "$from/$file" "$temp/$file" || ended=$?
    [ "$ended" = 0 ] || fail "$(why_not "$ended")"
    if "$rich"; then
        took=$(($(date +%s) - began))
        got=$(wc -c <"$temp/$file")
        did "Downloaded Rowcomb${named:+ $named}" "$(megabytes "$got") MB in $((took > 0 ? took : 1)) s"
    fi
    download "$from/SHA256SUMS" "$temp/sums" || fail "$from/SHA256SUMS could not be downloaded."
    want=$(grep "[ *]$file\$" "$temp/sums" | sed -n 1p | cut -d ' ' -f 1)
    got=$(checksum "$temp/$file")
    if [ -z "$got" ] || [ "$want" != "$got" ]; then fail "the download is damaged. Please try again."; fi
    tar -xzf "$temp/$file" -C "$temp" rowcomb/rowcomb || fail "the download could not be unpacked."
    did 'Checked that nothing is missing or damaged'

    # Try the new program where it will live, then swap it in at once. A copy that is running keeps working.
    mkdir -p "$to" || fail "$to could not be created."
    new=$to/.rowcomb-new-$$
    cp "$temp/rowcomb/rowcomb" "$new" || fail "$to can't be written to."
    chmod 755 "$new"
    is=$("$new" --version) || fail "the program doesn't run on this computer."
    mv -f "$new" "$to/rowcomb"
    new=
    changed=true

    number=${is#* }
    case "$was" in
        '') did "Installed in $(short "$to")" '' "Installed $is in $to" ;;
        "$number") did "Put version $number in place again" 'you had it already' "Installed $is in $to" ;;
        *) did "Updated from $was to $number" "in $(short "$to")" "Installed $is in $to" ;;
    esac
    start=rowcomb
    add_short_name
    case ":$PATH:" in
        *":$to:"*) found=true ;;
        *)
            found=false
            add_to_path
            ;;
    esac

    old=$(command -v rowcomb || :)
    if [ -n "$old" ] && [ "$old" != "$to/rowcomb" ]; then
        note "another copy at $old may start instead of this one."
    fi
    if "$rich"; then farewell; else plain_farewell; fi
}
plain_farewell() {
    if [ "$start" = rwc ]; then start='rowcomb, or rwc for short'; fi
    say ""
    if "$found"; then
        say "To start, go to a project and run: $start"
    else
        say "To start, open a new terminal, go to a project and run: $start"
    fi
}
# What to do next. Many people run this right in one of their projects.
farewell() {
    here=
    if [ "$PWD" != "$HOME" ]; then for f in .git .env compose.yaml docker-compose.yml; do [ ! -e "$f" ] || here=$PWD; done; fi
    printf '\n  %s%s%s %sRowcomb %s is ready%s\n' "$honey" "$logo" "$off" "$bold" "$number" "$off"
    if ! "$found"; then
        printf '  Open a new terminal, go to one of your projects and type:'
    elif [ -n "$here" ]; then
        printf '  To open the project you are in, type:'
    else
        printf '  Go to one of your projects and type:'
    fi
    printf '\n\n      %s%s%s%s\n\n' "$bold" "$honey" "$start" "$off"
    if ! "$found"; then
        case "$to" in
            *[!0-9A-Za-z/._-]*) printf '  %sIn this terminal, it already works as%s "%s/%s"\n' "$dim" "$off" "$to" "$start" ;;
            *) printf '  %sIn this terminal, it already works as%s %s/%s\n' "$dim" "$off" "$(short "$to")" "$start" ;;
        esac
    fi
    if [ -n "$was" ] && [ "$was" != "$number" ]; then
        printf '  %sWhat is new:%s https://github.com/engrmnaveed/rowcomb/releases/tag/v%s\n' "$dim" "$off" "$number"
    elif [ -z "$was" ]; then
        printf '  %sFirst steps:%s https://github.com/engrmnaveed/rowcomb#first-steps\n' "$dim" "$off"
    fi
    if [ -n "${notes:-}" ]; then printf '\n%s' "$notes"; fi
    printf '\n'
    # Rowcomb itself knows how to find coding agents, and asks whether to add its plugin to them.
    if [ -t 1 ] && knows 'plugin offer'; then "$to/rowcomb" plugin offer || :; fi
}
# Ctrl+C, or a terminal that was closed.
stopped() {
    if [ -n "$job" ]; then kill "$job" 2>/dev/null || :; fi
    if "$rich"; then
        printf '%s  %sStopped.%s' "$clear" "$bold" "$off"
        "$changed" || printf ' Nothing on your computer was changed.'
        printf '\n\n'
    fi
    exit 130
}

# Everything runs from here, so a download that stops halfway does nothing.
main() {
    version=
    to=
    remove=false
    named=
    set_up_display
    [ -n "${HOME:-}" ] || fail "HOME is not set."
    while [ "$#" -gt 0 ]; do
        case "$1" in
            -h | --help)
                usage
                exit 0
                ;;
            --uninstall) remove=true ;;
            --version | --to)
                [ -n "${2:-}" ] || fail "$1 needs a value. See --help."
                if [ "$1" = --to ]; then to=$2; else version=${2#v}; fi
                shift
                ;;
            *) fail "there is no option $1. See --help." ;;
        esac
        shift
    done
    case "$version" in *[!0-9A-Za-z.-]*) fail "$version is not a version." ;; esac
    to=${to:-$HOME/.local/bin}
    while [ "$to" != "${to%/}" ] && [ "$to" != / ]; do to=${to%/}; done
    case "$to" in
        /*) ;;
        *) to=$PWD/$to ;;
    esac
    case "$to" in *[:\"\$\`\\]*) fail "$to can't be used, because of a special character in its name." ;; esac
    heading
    if "$remove"; then uninstall; else install; fi
}
main "$@"
