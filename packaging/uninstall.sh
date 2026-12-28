#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-only
# Removes everything install.sh added, and what Screenlob has remembered.
# With --keep-settings the preferences and the known TVs stay.

set -eu
here=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
# shellcheck source=common.sh
. "$here/common.sh"

keep=
case ${1-} in
'') ;;
--keep-settings) keep=yes ;;
*) die "Usage: uninstall.sh [--keep-settings]" ;;
esac

[ "$(id -u)" -ne 0 ] || die "Run this as your normal user, without sudo."
have_session || die "Run this in a terminal inside your GNOME session. Nothing was removed."
only_one

installed_schemas() { # the folder with our settings, whichever version put it there
    local folder build
    build=$(builds_in "$EXTENSION_DIR" | head -n 1)
    for folder in "$UUID/v/${build:-none}" "$UUID" "${OLD_UUIDS[@]}"; do
        [ ! -e "$EXTENSIONS/$folder/schemas/gschemas.compiled" ] || {
            printf '%s' "$EXTENSIONS/$folder/schemas"
            return
        }
    done
}

settings() { gsettings --schemadir "$schemas" "$1" "$SETTINGS" "${@:2}"; }

title "Removing Screenlob"
set_enabled no
sleep 1     # the extension puts things back itself, if it is running
stop_engine

schemas=$(installed_schemas)
if [ -n "$schemas" ]; then
    # If it was not running, nobody has brought the notifications back.
    if [ "$(settings get banners-hidden-by-us)" = true ]; then
        gsettings set org.gnome.desktop.notifications show-banners true
        settings set banners-hidden-by-us false
        good "Switched your notifications back on, because Screenlob had muted them"
    fi
    [ -n "$keep" ] || settings reset-recursively
fi

rm -f "$SERVICE_FILE"
remove_old_names
remove_unfinished
[ -n "$keep" ] || rm -rf "${STATE_DIR:?}"
# This script is in the last one, so that it can be run again if anything fails.
rm -rf "${EXTENSION_DIR:?}" "${ENGINE_DIR:?}"
reload_bus

if [ -n "$keep" ]; then
    good "Removed. Your settings and the TVs it knows are kept for next time."
else
    good "Removed, with its settings and the TVs it knows"
fi
good "The button is gone from the menu, so there is no need to log out"
say ""
