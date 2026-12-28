#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-only
# Runs a command inside a GNOME Shell of its own: hidden, with its own buses,
# home, runtime folder and settings. The real desktop does not notice.
#
#   tests/hidden-shell.sh FOLDER COMMAND...
#
# FOLDER is kept afterwards; shell.log is in it. LANG sets the language.
# PIPEWIRE=1 adds a PipeWire without any real devices, for a real engine.
#
# It has a network of its own too, so that no engine can reach a TV at home.
set -e
here=$(cd "$(dirname "$0")/.." && pwd)
if [ -z "$SCREENLOB_NETWORK" ]; then
    exec env SCREENLOB_NETWORK=1 unshare --map-current-user --net --keep-caps sh -c '
        ip link set lo up
        ip link add tv0 type dummy
        ip address add 10.99.0.1/24 dev tv0
        ip link set tv0 up
        ip route add default dev tv0
        exec setpriv --ambient-caps -all --inh-caps -all "$@"' sh "$here/tests/hidden-shell.sh" "$@"
fi
if [ -z "$SCREENLOB_INNER" ]; then
    mkdir -p "$1/run"
    chmod 700 "$1/run"
    base=$(cd "$1" && pwd)
    shift
    exec env -u DISPLAY -u DBUS_SESSION_BUS_ADDRESS \
        -u XDG_CONFIG_HOME -u XDG_CACHE_HOME -u XDG_STATE_HOME \
        XDG_DATA_HOME="$base/.local/share" \
        SCREENLOB_INNER=1 TEST_DIR="$base" HOME="$base" \
        XDG_RUNTIME_DIR="$base/run" GSETTINGS_BACKEND=${BACKEND:-keyfile} \
        WAYLAND_DISPLAY=screenlob-test NO_AT_BRIDGE=1 GTK_A11Y=none \
        dbus-run-session -- "$here/tests/hidden-shell.sh" "$@"
fi

# An empty system bus too: a stray click must not reach the real Wi-Fi.
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$TEST_DIR/run/system"
dbus-daemon --session --nofork --nopidfile --address="$DBUS_SYSTEM_BUS_ADDRESS" 2>/dev/null &
# An installed engine would outlive the bus that started it.
trap 'set +e; kill $(jobs -p) 2>/dev/null; pkill -f "^$TEST_DIR/.local/lib/screenlob/screenlob "' EXIT
wait_for() { # SOCKET
    for _ in {1..100}; do
        [ ! -S "$1" ] || return 0
        sleep 0.1
    done
    echo "FAIL  hidden-shell.sh: there is no $1. Maybe its path is too long for a socket."
    exit 1
}
wait_for "$TEST_DIR/run/system"

if [ -n "$PIPEWIRE" ]; then
    pipewire >"$TEST_DIR/pipewire.log" 2>&1 &
    wait_for "$XDG_RUNTIME_DIR/pipewire-0"
    # "policy" leaves the sound cards alone.
    wireplumber -p policy >"$TEST_DIR/wireplumber.log" 2>&1 &
    pipewire-pulse >"$TEST_DIR/pulse.log" 2>&1 &
    pw-metadata -n settings 0 >/dev/null
fi

# After an upgrade GNOME asks its website for new extensions, and loads none
# until it has an answer, which does not come from this network.
mkdir -p "$HOME/.local/share/gnome-shell"
touch "$HOME/.local/share/gnome-shell/update-check-$(gnome-shell --version | grep -oE '[0-9]+' | head -n 1)"
gsettings set org.gnome.shell welcome-dialog-last-shown-version 999
# BARE=1 leaves out the extension, to test the installer.
if [ -z "$BARE" ]; then
    mkdir -p "$XDG_DATA_HOME/gnome-shell/extensions"
    cp -r "$here/build/extension" "$XDG_DATA_HOME/gnome-shell/extensions/screenlob@dziurka.github.io"
    gsettings set org.gnome.shell enabled-extensions "['screenlob@dziurka.github.io']"
fi
gsettings set org.gnome.desktop.interface enable-animations false
"$@"
