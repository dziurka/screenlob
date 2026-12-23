#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Removes everything install.sh added, and what Screenlob has remembered.

set -eu
here=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
# shellcheck source=common.sh
. "$here/common.sh"

[ "$(id -u)" -ne 0 ] || die "Uruchom to jako zwykły użytkownik, bez sudo."

settings() {
    gsettings --schemadir "$EXTENSION_DIR/schemas" "$1" "$SETTINGS" "${@:2}"
}

set_enabled no
sleep 1     # the extension puts things back itself, if it is running
stop_engine

if [ -e "$EXTENSION_DIR/schemas/gschemas.compiled" ]; then
    # If it was not running, nobody has brought the notifications back.
    if [ "$(settings get banners-hidden-by-us)" = true ]; then
        gsettings set org.gnome.desktop.notifications show-banners true
        say "Powiadomienia były wyciszone przez Screenlob, więc włączyłem je z powrotem."
    fi
    settings reset-recursively
fi

rm -f "$SERVICE_FILE"
rm -rf "${EXTENSION_DIR:?}" "${STATE_DIR:?}" "${ENGINE_DIR:?}"
reload_bus

say "Screenlob usunięty, razem z ustawieniami i zapamiętanymi telewizorami."
say "Przycisk zniknął od razu, wylogowanie nie jest konieczne."
