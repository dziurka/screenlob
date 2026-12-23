# SPDX-License-Identifier: GPL-3.0-or-later
# shellcheck shell=bash disable=SC2034
# Shared by install.sh and uninstall.sh: where things are, and how to stop them.

UUID=screenlob@screenlob.org
SETTINGS=org.gnome.shell.extensions.screenlob
BUS_NAME=org.screenlob.Engine1
BUS_PATH=/org/screenlob/Engine1

DATA=${XDG_DATA_HOME:-$HOME/.local/share}
ENGINE_DIR=$HOME/.local/lib/screenlob
SERVICE_DIR=$DATA/dbus-1/services
SERVICE_FILE=$SERVICE_DIR/$BUS_NAME.service
EXTENSION_DIR=$DATA/gnome-shell/extensions/$UUID
STATE_DIR=${XDG_STATE_HOME:-$HOME/.local/state}/screenlob

say() { printf '%s\n' "$*"; }
die() { say "$*" >&2; exit 1; }

bus() { # METHOD ARGS...: asks the session bus itself
    gdbus call --session --dest org.freedesktop.DBus \
        --object-path /org/freedesktop/DBus --method "org.freedesktop.DBus.$1" "${@:2}"
}

reload_bus() { bus ReloadConfig >/dev/null; }

engine_runs() { [ "$(bus NameHasOwner "$BUS_NAME")" = '(true,)' ]; }

stop_engine() {
    engine_runs || return 0

    local state pid
    state=$(gdbus call --session --dest "$BUS_NAME" --object-path "$BUS_PATH" \
        --method org.freedesktop.DBus.Properties.Get "$BUS_NAME" State 2>/dev/null || true)
    case $state in
    *"'connecting'"* | *"'needs_pin'"* | *"'casting'"* | *"'reconnecting'"*)
        say "Trwa rzucanie na telewizor. Kończę je."
        gdbus call --session --dest "$BUS_NAME" --object-path "$BUS_PATH" \
            --method "$BUS_NAME.Stop" >/dev/null || true
        sleep 1
        ;;
    esac

    pid=$(bus GetConnectionUnixProcessID "$BUS_NAME" 2>/dev/null | grep -oE '[0-9]+' | tail -n 1 || true)
    [ -z "$pid" ] || kill "$pid" 2>/dev/null || true
    for _ in $(seq 100); do
        engine_runs || return 0
        sleep 0.1
    done
    die "Silnik Screenlob nie chce się zakończyć (proces $pid). Zakończ go i spróbuj jeszcze raz."
}

set_enabled() { # yes | no
    local list
    list=$(gsettings get org.gnome.shell enabled-extensions)
    # Take it out in any case, so that it is never there twice.
    list=$(printf '%s' "$list" | sed "s/@as //; s/, *'$UUID'//g; s/'$UUID', *//g; s/'$UUID'//g")
    if [ "$1" = yes ]; then
        if [ "$list" = '[]' ]; then
            list="['$UUID']"
        else
            list="${list%]}, '$UUID']"
        fi
    fi
    gsettings set org.gnome.shell enabled-extensions "$list"

    list=$(gsettings get org.gnome.shell disabled-extensions |
        sed "s/@as //; s/, *'$UUID'//g; s/'$UUID', *//g; s/'$UUID'//g")
    gsettings set org.gnome.shell disabled-extensions "$list"
}
