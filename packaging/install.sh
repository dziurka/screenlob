#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-only
# Installs Screenlob, or updates it, for the current user only. No sudo.
# Lives in the archive made by build.sh, next to the files it copies. On its own,
# as "curl ADDRESS/install.sh | bash", it downloads that archive first. So does the
# copy it leaves in ~/.local/lib/screenlob, for update.sh.

set -eu

# Where the archive and SHA256SUMS are downloaded from.
RELEASES=${SCREENLOB_RELEASES-https://github.com/dziurka/screenlob/releases/latest/download}

problems=()     # these stop the installation
warnings=()     # these do not
parts=()        # what has to be installed, see package_of
extras=()       # what would be nice to have, likewise
failure=        # what to say if the script ends now

stop() { printf '%s\n' "$*" >&2; exit 1; }

usage() {
    cat <<'END'
Usage: install.sh [--uninstall [--keep-settings]]

Installs Screenlob for the current user, or updates it.
  --uninstall        remove Screenlob, its settings and the TVs it knows
  --keep-settings    with --uninstall: keep the settings and the known TVs
END
}

find_system() { # sets system: fedora, atomic, debian, arch, solus or nothing
    local ids
    # shellcheck source=/dev/null
    ids=$(. /etc/os-release 2>/dev/null && printf ' %s %s ' "${ID-}" "${ID_LIKE-}") || ids=
    case $ids in
    *' fedora '*) system=fedora; [ ! -e /run/ostree-booted ] || system=atomic ;;
    *' debian '* | *' ubuntu '*) system=debian ;;
    *' arch '*) system=arch ;;
    *' solus '*) system=solus ;;
    *) system= ;;
    esac
}

package_of() { # PART: what this system calls it
    case $system:$1 in
    fedora:tools | atomic:tools) echo gstreamer1 ;;
    fedora:base | atomic:base) echo gstreamer1-plugins-base ;;
    fedora:good | atomic:good) echo gstreamer1-plugins-good ;;
    fedora:va | atomic:va) echo gstreamer1-plugins-bad-free ;;
    fedora:x264 | atomic:x264) echo gstreamer1-plugins-ugly ;;
    fedora:pipewiresrc | atomic:pipewiresrc) echo pipewire-gstreamer ;;
    fedora:pipewire | atomic:pipewire) echo pipewire-utils ;;

    debian:tools) echo gstreamer1.0-tools ;;
    debian:base) echo gstreamer1.0-plugins-base ;;
    debian:good) echo gstreamer1.0-plugins-good ;;
    debian:va) echo gstreamer1.0-plugins-bad ;;
    debian:x264) echo gstreamer1.0-plugins-ugly ;;
    debian:pipewiresrc) echo gstreamer1.0-pipewire ;;
    debian:pipewire) echo pipewire-bin ;;

    arch:tools) echo gstreamer ;;
    arch:base) echo gst-plugins-base ;;
    arch:good) echo gst-plugins-good ;;
    arch:va) echo gst-plugin-va ;;
    arch:x264) echo gst-plugins-ugly ;;
    arch:pipewiresrc) echo gst-plugin-pipewire ;;
    arch:pipewire) echo pipewire ;;

    solus:tools) echo gstreamer ;;
    solus:base) echo gstreamer-plugins-base ;;
    solus:good) echo gstreamer-plugins-good ;;
    solus:va) echo gstreamer-plugins-bad ;;
    solus:x264) echo gstreamer-plugins-ugly ;;
    solus:pipewiresrc) echo gstreamer-plugin-pipewire ;;
    solus:pipewire) echo pipewire ;;

    *:tools) echo "GStreamer tools (gst-inspect-1.0)" ;;
    *:base) echo "GStreamer base plugins" ;;
    *:good) echo "GStreamer good plugins" ;;
    *:va) echo "GStreamer VA plugin" ;;
    *:x264) echo "GStreamer x264 plugin" ;;
    *:pipewiresrc) echo "GStreamer PipeWire plugin" ;;
    *:pipewire) echo "PipeWire tools (pw-cli, pw-metadata)" ;;
    esac
}

how_to_install() { # PART...: the command for them, or their names
    local names
    names=$(for part in "$@"; do package_of "$part"; done | sort -u)
    case $system in
    fedora) say "  sudo dnf install ${names//$'\n'/ }" ;;
    atomic) say "  rpm-ostree install ${names//$'\n'/ }   (then restart the computer)" ;;
    debian) say "  sudo apt install ${names//$'\n'/ }" ;;
    arch) say "  sudo pacman -S --needed ${names//$'\n'/ }" ;;
    solus) say "  sudo eopkg install ${names//$'\n'/ }" ;;
    *) say "  - ${names//$'\n'/$'\n'  - }" ;;
    esac
}

has_element() { gst-inspect-1.0 --exists "$1" 2>/dev/null; }

need_element() { # ELEMENT PART
    has_element "$1" && return
    problems+=("the GStreamer element $1 is missing")
    parts+=("$2")
}

check_libraries() {
    local missing
    missing=$(LC_ALL=C ldd "$here/screenlob" 2>&1 | grep 'not found' || true)
    case $missing in
    '') ;;
    *GLIBC_*) problems+=("this system is too old: its C library (glibc) is older than the one Screenlob was built for") ;;
    *)
        problems+=("system libraries are missing:"$'\n'"$missing")
        parts+=(tools base)
        ;;
    esac
}

check_gstreamer() {
    command -v gst-inspect-1.0 >/dev/null || {
        problems+=("the program gst-inspect-1.0 is missing, so GStreamer cannot be checked")
        parts+=(tools pipewiresrc base good)
        return
    }
    need_element pipewiresrc pipewiresrc
    need_element appsink base
    need_element videoconvertscale base
    need_element opusenc base
    need_element videocrop good
    need_element pulsesrc good
    need_element vp8enc good

    has_element vapostproc || {
        warnings+=("GStreamer finds no VA graphics driver, so the processor does all the work. It may run hotter and less smoothly.")
        extras+=(va)
    }
    if ! has_element x264enc && ! has_element vah264enc && ! has_element vah264lpenc && ! has_element nvh264enc; then
        warnings+=("AirPlay and Google Cast mirroring need an H.264 encoder, and there is none. Only TVs that can open the Screenlob page will work.")
        extras+=(x264)
    fi
}

# The TV sends to these: 5353 finds it, 60000 is AirPlay, 60001 is its web browser.
check_firewall() {
    local open services
    if systemctl is-active --quiet firewalld 2>/dev/null; then
        # Fedora Workstation leaves the high ports open.
        open=$(timeout 5 firewall-cmd --list-ports </dev/null 2>/dev/null || true)
        services=$(timeout 5 firewall-cmd --list-services </dev/null 2>/dev/null || true)
        if [[ " $services " == *" mdns "* ]] || udp_is_open 5353 "$open"; then
            udp_is_open 60000 "$open" && udp_is_open 60001 "$open" && return
        fi
        warn_of_firewall "sudo firewall-cmd --permanent --add-port=5353/udp --add-port=60000-60001/udp" \
            "sudo firewall-cmd --reload"
    elif grep -qi '^ENABLED=yes' /etc/ufw/ufw.conf 2>/dev/null; then
        # Its service is active on Ubuntu even with the firewall off. It lets 5353 in.
        warn_of_firewall "sudo ufw allow 60000:60001/udp"
    fi
}

warn_of_firewall() { # COMMAND...
    warnings+=("the firewall may keep the TV out. To let it in:$(printf '\n  %s' "$@")")
}

udp_is_open() { # PORT "80/tcp 1025-65535/udp ..."
    local entry range
    for entry in $2; do
        [ "${entry#*/}" = udp ] || continue
        range=${entry%/*}
        [ "$1" -ge "${range%-*}" ] && [ "$1" -le "${range#*-}" ] && return
    done
    return 1
}

check_computer() {
    [ "$(id -u)" -ne 0 ] || die "Run this as your normal user, without sudo."
    [ "$(uname -m)" = x86_64 ] ||
        die "Screenlob only runs on x86_64 processors for now, and this one is $(uname -m)."
    local program
    for program in gdbus gsettings; do
        command -v "$program" >/dev/null || die "The program $program is missing. Nothing was installed."
    done
    have_session || die "Run this in a terminal inside your GNOME session. Nothing was installed."
    # It goes into the D-Bus service file in quotes.
    [[ $ENGINE_DIR != *[\'\\]* ]] ||
        die "Screenlob cannot be installed in a home folder with a quote or a backslash in its name."
    grep -q "\"uuid\": *\"$UUID\"" "$here/extension/metadata.json" ||
        die "This archive does not fit together: the extension is not $UUID. Nothing was installed."
    build=$(builds_in "$here/extension" | head -n 1)
    [ -n "$build" ] ||
        die "This archive does not fit together: it has no build of the extension. Nothing was installed."
    grep -qF "$BUS_NAME" "$here/screenlob" ||
        die "This archive does not fit together: the engine is not $BUS_NAME. Nothing was installed."

    find_system

    local gnome
    gnome=$(gnome-shell --version 2>/dev/null | grep -oE '[0-9]+' | head -n 1 || true)
    [ "$gnome" = 50 ] || [ "$gnome" = 51 ] ||
        problems+=("Screenlob needs GNOME 50 or 51, and this computer has ${gnome:-no GNOME Shell}")

    check_libraries
    check_gstreamer

    for program in pw-cli pw-metadata; do
        command -v "$program" >/dev/null || {
            problems+=("the program $program is missing")
            parts+=(pipewire)
        }
    done
    check_firewall
}

report() { # leaves when something is wrong
    local line
    if [ ${#warnings[@]} -gt 0 ]; then
        for line in "${warnings[@]}"; do say "Note: $line"; done
        if [ ${#extras[@]} -gt 0 ]; then
            say "Optional, for the notes above:"
            how_to_install "${extras[@]}"
            case "$system ${extras[*]}" in
            fedora*x264* | atomic*x264*)
                say "  (gstreamer1-plugins-ugly comes from RPM Fusion: https://rpmfusion.org/Configuration)" ;;
            esac
        fi
        say ""
    fi
    [ ${#problems[@]} -gt 0 ] || return 0

    say "Nothing was installed, because:"
    for line in "${problems[@]}"; do say "  - $line"; done
    if [ ${#parts[@]} -gt 0 ]; then
        say ""
        say "Install what is missing, then run this again:"
        how_to_install "${parts[@]}"
    fi
    exit 3      # update.sh knows this one
}

# Everything new is written next to the old first: that is what a full disk or Ctrl+C
# can stop. Then replace_files only renames.
prepare_files() {
    local receiver environment=
    remove_unfinished
    mkdir -p "$ENGINE_NEW" "$SERVICE_DIR" "$EXTENSIONS"

    install -m 755 "$here"/{screenlob,install.sh,update.sh,uninstall.sh,common.sh} "$ENGINE_NEW/"
    cp "$here"/LICENSE* "$here/credits.txt" "$here/ENGINE-VERSION" "$ENGINE_NEW/"

    receiver=$(cat "$here/RECEIVER")
    [ -z "$receiver" ] || environment="/usr/bin/env SCREENLOB_RECEIVER=$receiver "
    cat >"$SERVICE_FILE.new" <<END
[D-BUS Service]
Name=$BUS_NAME
Exec=$environment'$ENGINE_DIR/screenlob' serve
END

    cp -R "$here/extension" "$EXTENSION_NEW"
    builds_to_name >"$EXTENSION_NEW/current"
    # With a wrong list nothing would start at the next login.
    local first
    read -r first <"$EXTENSION_NEW/current"
    [ "$first" = "$build" ] || exit 1
}

# The one that runs comes before the others: after several updates that did not work,
# it is the only one known to be good.
builds_to_name() {
    local name names=("$build")
    while read -r name; do
        [[ " ${names[*]} " == *" $name "* ]] || names+=("$name")
    done < <(builds_in "$EXTENSION_DIR" running; builds_in "$EXTENSION_DIR")
    printf '%s\n' "${names[@]:0:3}"
}

replace_files() {
    mv -f "$ENGINE_NEW"/* "$ENGINE_DIR/"
    mv -f "$SERVICE_FILE.new" "$SERVICE_FILE"
    remove_old_names
    reload_bus
    replace_extension
}

# The running GNOME may be using these files, and the loader in it swaps to the
# new build as soon as "current" names it, so that one comes last.
replace_extension() {
    local file
    # Versions before 0.5.0 had no builds. Nothing of theirs is needed.
    [ -d "$EXTENSION_DIR/v" ] || rm -rf "${EXTENSION_DIR:?}"
    mkdir -p "$EXTENSION_DIR/v"

    [ -d "$EXTENSION_DIR/v/$build" ] ||
        mv -T "$EXTENSION_NEW/v/$build" "$EXTENSION_DIR/v/$build"
    for file in metadata.json extension.js prefs.js current; do
        mv -f "$EXTENSION_NEW/$file" "$EXTENSION_DIR/$file"
    done
    remove_unused_builds
}

remove_unused_builds() {
    local folder used
    # "current" names the build that ran when the list was made. If a swap has finished
    # since then, "running" may name another one.
    used=$(cat "$EXTENSION_DIR/current" "$EXTENSION_DIR/running" 2>/dev/null || true)
    for folder in "$EXTENSION_DIR"/v/*; do
        grep -qxF "${folder##*/}" <<<"$used" || rm -rf "${folder:?}"
    done
}

# What the running GNOME has of us. Sets session:
#   new      nothing, it has never seen the extension
#   loader   a version that swaps itself, so there is no need to log out
#   old      0.4.0 or older, whose code stays in its memory until the next login
#   unknown  it does not answer
find_session() {
    local info
    info=$(gdbus call --session --dest org.gnome.Shell --object-path /org/gnome/Shell \
        --timeout 5 --method org.gnome.Shell.Extensions.GetExtensionInfo "$UUID" 2>/dev/null) || info=
    case $info in
    '') session=unknown ;;
    *"'screenlob-loader'"*) session=loader ;;
    *"'uuid'"*) session=old ;;
    *) session=new ;;
    esac
}

# GNOME looks for new extensions only at login. Its own console can load one at
# once, also on Wayland, but only one this session has never seen.
can_load_now() {
    [ "$session" = new ] &&
        [ "$(gsettings get org.gnome.shell development-tools 2>/dev/null)" = true ] &&
        [ "$(gsettings get org.gnome.desktop.lockdown disable-command-line 2>/dev/null)" = false ]
}

how_to_start() {
    if [ "$(gsettings get org.gnome.shell disable-user-extensions 2>/dev/null)" = true ]; then
        say "Extensions are switched off for all of GNOME. Switch them on in the Extensions"
        say "app, then log out and back in."
    elif [ "$session" = loader ]; then
        say "It starts by itself in a moment, or when the cast to your TV ends. There is no"
        say "need to log out."
    elif can_load_now; then
        say "To use it now, without logging out:"
        say "  1. Copy this line:"
        say ""
        say "const m=Main.extensionManager,u='$UUID';m.lookup(u)||m.loadExtension(m.createExtensionObject(u,Gio.File.new_for_path(global.userdatadir+'/extensions/'+u),2))"
        say ""
        say "  2. Press Alt+F2, type lg and press Enter. GNOME's own console opens."
        say "  3. Paste the line with Ctrl+V, press Enter, then Esc to close the console."
        say ""
        say "Or log out and back in. You need only one of the two, and only this once."
    else
        say "Now log out and back in, for the last time: later updates start by themselves."
    fi
    say ""
    say "The Screenlob button is in the menu in the top right corner."
}

clean_up() {
    remove_unfinished
    [ -z "$failure" ] || say "$failure" >&2
}

install_from_here() {
    check_computer
    report
    only_one

    trap clean_up EXIT
    failure="Could not copy the new files, so nothing was changed. Is the disk full?"
    prepare_files
    failure=

    local done_what=Installed
    [ ! -e "$ENGINE_DIR/screenlob" ] || done_what=Updated
    find_session
    # The loader stops the old engine itself, once nothing is being cast.
    [ "$session" = loader ] || stop_engine
    if has_old_extension; then
        # Out of the running GNOME first: it does not like its folder to vanish.
        set_enabled no
        sleep 1
    fi
    failure="The installation has stopped halfway. Run it again."
    replace_files
    is_enabled || set_enabled yes
    failure=

    say "$done_what: Screenlob $(cat "$here/VERSION")."
    say ""
    how_to_start
    say ""
    say "To remove it:   $ENGINE_DIR/uninstall.sh"
    say "Its log:        journalctl --user -b -t screenlob"
}

fetch() { # FILE FOLDER
    # Nothing unencrypted, except from this computer, for tests.
    local allowed='=https'
    case $RELEASES in
    http://127.0.0.1:*) allowed='=http' ;;
    esac
    curl --proto "$allowed" --proto-redir "$allowed" --fail --location --silent --show-error \
        --connect-timeout 15 --speed-limit 1000 --speed-time 20 --retry 2 \
        --output "$2/$1" "$RELEASES/$1" ||
        stop "Could not download $RELEASES/$1. Nothing was changed."
}

# The sum comes from the same place as the archive: it finds a broken download,
# not a dishonest server.
download_and_run() { # install.sh or uninstall.sh, with its arguments
    [ "$(id -u)" -ne 0 ] || stop "Run this as your normal user, without sudo."
    local program
    for program in curl sha256sum tar; do
        command -v "$program" >/dev/null || stop "The program $program is missing."
    done

    downloads=$(mktemp -d)
    trap 'rm -rf "${downloads:?}"' EXIT

    printf 'Downloading Screenlob…\n'
    fetch SHA256SUMS "$downloads"
    local sum name
    read -r sum name <"$downloads/SHA256SUMS" || true
    [[ $sum =~ ^[0-9a-f]{64}$ && ${name-} =~ ^screenlob-[0-9]+(\.[0-9]+)*\.tar\.gz$ ]] ||
        stop "The file SHA256SUMS does not look right. Nothing was changed."
    fetch "$name" "$downloads"
    (cd "$downloads" && printf '%s  %s\n' "$sum" "$name" | sha256sum --check --status) ||
        stop "The download is damaged (wrong SHA-256 sum). Nothing was changed."

    tar -xzf "$downloads/$name" -C "$downloads" ||
        stop "Could not unpack the download, so nothing was changed. Is the disk full?"
    # Not run by itself, as some computers forbid that for temporary files.
    bash "$downloads/${name%.tar.gz}/$1" "${@:2}" </dev/null
}

# Last, so that half a download does nothing at all.
main() {
    local remove=
    case ${1-} in
    '') ;;
    --uninstall) remove=yes; shift ;;
    --help | -h) usage; exit ;;
    *) usage >&2; exit 2 ;;
    esac
    [ -n "$remove" ] || [ $# -eq 0 ] || { usage >&2; exit 2; }

    local script=${BASH_SOURCE[0]-}
    here=
    [ ! -f "$script" ] || here=$(cd "$(dirname "$(readlink -f "$script")")" && pwd)
    if [ -n "$here" ] && [ -f "$here/common.sh" ] && [ -d "$here/extension" ]; then
        [ -z "$remove" ] || exec "$here/uninstall.sh" "$@"
        # shellcheck source=common.sh
        . "$here/common.sh"
        install_from_here
    elif [ -n "$remove" ] && [ -x "$HOME/.local/lib/screenlob/uninstall.sh" ]; then
        exec "$HOME/.local/lib/screenlob/uninstall.sh" "$@"
    elif [ -n "$remove" ]; then
        download_and_run uninstall.sh "$@"
    else
        download_and_run install.sh
    fi
}

main "$@"
