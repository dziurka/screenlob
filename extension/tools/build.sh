#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Builds build/screenlob@dziurka.github.io.shell-extension.zip
set -e
cd "$(dirname "$0")/.."
mkdir -p build
gnome-extensions pack src --force --out-dir=build --podir="$PWD/po" \
    --extra-source=lib --extra-source=ui --extra-source=icons --extra-source=prefs \
    --extra-source="$PWD/LICENSE"
ls build/*.zip
