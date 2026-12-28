# SPDX-License-Identifier: GPL-3.0-only
# shellcheck shell=bash disable=SC2034
# Shared by install.sh and uninstall.sh: where things are, and how to stop them.

UUID=screenlob@dziurka.github.io
OLD_UUIDS=(screenlob@screenlob.org)         # of 0.1 and 0.2
SETTINGS=org.gnome.shell.extensions.screenlob
BUS_NAME=io.github.dziurka.Screenlob.Engine1
OLD_BUS_NAMES=(org.screenlob.Engine1)       # likewise

DATA=${XDG_DATA_HOME:-$HOME/.local/share}
ENGINE_DIR=$HOME/.local/lib/screenlob
SERVICE_DIR=$DATA/dbus-1/services
SERVICE_FILE=$SERVICE_DIR/$BUS_NAME.service
EXTENSIONS=$DATA/gnome-shell/extensions
EXTENSION_DIR=$EXTENSIONS/$UUID
# Where a new version waits until all of it is there.
ENGINE_NEW=$ENGINE_DIR/.new
EXTENSION_NEW=$DATA/gnome-shell/screenlob.new
STATE_DIR=${XDG_STATE_HOME:-$HOME/.local/state}/screenlob

bold='' dim='' green='' yellow='' red='' cyan='' plain=''
if [ -t 1 ] && [ -z "${NO_COLOR-}" ] && [ "${TERM-dumb}" != dumb ]; then
    bold=$'\e[1m' dim=$'\e[2m' green=$'\e[32m' yellow=$'\e[33m' red=$'\e[31m' cyan=$'\e[36m' plain=$'\e[0m'
fi
tick='*'
case ${LC_ALL:-${LC_CTYPE:-${LANG-}}} in *[Uu][Tt][Ff]*8*) tick=✓ ;; esac

say() { printf '%s\n' "$*"; }
title() { printf '\n  %s\n\n' "$bold$*$plain"; }
good() { say "  $green$tick$plain $*"; }
command_line() { say "      $cyan$*$plain"; }

text() { # INDENT TEXT: wrapped to a narrow terminal
    fold -s -w $((76 - ${#1})) <<<"$2" | sed "s/^/$1/; s/ *$//"
}

mark() { # SIGN TEXT: lines of TEXT that start with a space are commands
    local line first="  $1$plain "
    while IFS= read -r line; do
        case $line in
        ' '*) command_line "${line#"${line%%[! ]*}"}" ;;
        *) text '    ' "$line" ;;
        esac
    done <<<"$2" | sed "1s/^    /$first/"
}

die() {
    if [ -t 2 ]; then mark "${red}x" "$*" >&2; else say "$*" >&2; fi
    exit 1
}

bus() { # METHOD ARGS...: asks the session bus itself
    gdbus call --session --dest org.freedesktop.DBus \
        --object-path /org/freedesktop/DBus --method "org.freedesktop.DBus.$1" "${@:2}"
}

# Without a session bus everything below would fail halfway.
have_session() { bus GetId >/dev/null 2>&1; }

# The button for an update and a terminal must not do this at the same time. The lock
# is on a folder that is there anyway, and ends with the script.
only_one() {
    local folder=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}
    [ -d "$folder" ] || return 0
    exec 9<"$folder"
    flock -n 9 || die "Screenlob is being installed or removed already. Wait until that is done."
}

reload_bus() { bus ReloadConfig >/dev/null; }

runs() { [ "$(bus NameHasOwner "$1")" = '(true,)' ]; } # BUS NAME

stop_engine() { # this version's, and one that an older version may have left
    local name
    for name in "$BUS_NAME" "${OLD_BUS_NAMES[@]}"; do stop_one "$name"; done
}

stop_one() { # BUS NAME
    runs "$1" || return 0

    local state pid path=/${1//.//}
    state=$(gdbus call --session --dest "$1" --object-path "$path" --timeout 5 \
        --method org.freedesktop.DBus.Properties.Get "$1" State 2>/dev/null || true)
    case $state in
    *"'connecting'"* | *"'needs_pin'"* | *"'casting'"* | *"'reconnecting'"*)
        good "Stopped the cast to your TV"
        gdbus call --session --dest "$1" --object-path "$path" --timeout 5 \
            --method "$1.Stop" >/dev/null || true
        sleep 1
        ;;
    esac

    pid=$(bus GetConnectionUnixProcessID "$1" 2>/dev/null | grep -oE '[0-9]+' | tail -n 1 || true)
    [ -z "$pid" ] || kill "$pid" 2>/dev/null || true
    for _ in $(seq 100); do
        runs "$1" || return 0
        sleep 0.1
    done
    die "The Screenlob engine does not want to stop (process $pid). End it and try again."
}

# A build is one version of the extension, in its own folder: v/0.5.0-1a2b3c4d.
# The file "current" names up to three, best first. The loader runs the first one
# and falls back to the others.
BUILD_NAME='^[0-9]+\.[0-9]+\.[0-9]+-[0-9a-f]{8}$'

builds_in() { # EXTENSION FOLDER [FILE]: the builds that FILE names and that are there
    local build file=$1/${2:-current}
    [ -f "$file" ] || return 0
    while read -r build; do
        if [[ $build =~ $BUILD_NAME ]] && [ -d "$1/v/$build" ]; then
            printf '%s\n' "$build"
        fi
    done <"$file"
}

without_us() { # KEY: that list of extensions, without any of our names
    local list uuid
    list=$(gsettings get org.gnome.shell "$1" | sed 's/^@as //')
    for uuid in "$UUID" "${OLD_UUIDS[@]}"; do
        list=$(printf '%s' "$list" | sed "s/, *'$uuid'//g; s/'$uuid', *//g; s/'$uuid'//g")
    done
    printf '%s' "$list"
}

is_enabled() {
    [[ $(gsettings get org.gnome.shell enabled-extensions) == *"'$UUID'"* ]] &&
        [[ $(gsettings get org.gnome.shell disabled-extensions) != *"'$UUID'"* ]]
}

set_enabled() { # yes | no
    local list
    # Taken out in any case, so that it is never there twice.
    list=$(without_us enabled-extensions)
    if [ "$1" = yes ]; then
        if [ "$list" = '[]' ]; then
            list="['$UUID']"
        else
            list="${list%]}, '$UUID']"
        fi
    fi
    gsettings set org.gnome.shell enabled-extensions "$list"
    gsettings set org.gnome.shell disabled-extensions "$(without_us disabled-extensions)"
}

has_old_extension() {
    local uuid
    for uuid in "${OLD_UUIDS[@]}"; do [ ! -d "$EXTENSIONS/$uuid" ] || return 0; done
    return 1
}

remove_unfinished() { # what an installation leaves when it is cut short
    rm -rf "${ENGINE_NEW:?}" "${EXTENSION_NEW:?}" "${SERVICE_FILE:?}.new"
}

remove_old_names() { # what an older version left under names no longer used
    local uuid name
    for name in "${OLD_BUS_NAMES[@]}"; do rm -f "$SERVICE_DIR/${name:?}.service"; done
    for uuid in "${OLD_UUIDS[@]}"; do rm -rf "${EXTENSIONS:?}/${uuid:?}"; done
}
