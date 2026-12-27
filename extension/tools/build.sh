#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-only
# Builds build/extension/, the folder that GNOME finds: the loader, and the extension
# itself in v/NAME. See docs/live-update.md.
#
#   tools/build.sh [FOLDER]     somewhere else than in build/
set -e
out=$(realpath -m "${1:-$(dirname "$0")/../build}")
cd "$(dirname "$0")/.."
rm -rf "${out:?}/extension"
mkdir -p "$out/extension/v"
new=$out/extension/v/new

gnome-extensions pack src --force --out-dir="$out" --podir="$PWD/po" \
    --extra-source=lib --extra-source=ui --extra-source=icons --extra-source=prefs \
    --extra-source="$PWD/LICENSE"
python3 -m zipfile -e "$out"/screenlob@*.zip "$new"
rm "$out"/screenlob@*.zip
glib-compile-schemas --strict "$new/schemas"

# GNOME reads no file twice, so other code needs another name.
version=$(sed -n 's/.*"version-name": "\(.*\)".*/\1/p' src/metadata.json)
sum=$(cd "$new" && find . -type f -print0 | LC_ALL=C sort -z | xargs -0 sha256sum | sha256sum)
name=$version-${sum:0:8}
mv "$new" "$out/extension/v/$name"

cp loader/extension.js loader/prefs.js "$out/extension/"
# The number tells install.sh whether GNOME runs this loader already.
sed '1s/{/{\n    "screenlob-loader": 1,/' src/metadata.json >"$out/extension/metadata.json"
echo "$name" >"$out/extension/current"
echo "$name"
