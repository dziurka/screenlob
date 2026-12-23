#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Puts the engine, the extension and the installer into one archive.
#
#   packaging/build.sh ENGINE [FOLDER]     ENGINE is the release build
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
engine=$(readlink -f "$1")
out=$(mkdir -p "${2:-$root/target/package}" && cd "${2:-$root/target/package}" && pwd)

version=$(sed -n 's/.*"version-name": "\(.*\)".*/\1/p' "$root/extension/src/metadata.json")
revision=$(git -C "$root" log -1 --format=%h -- src Cargo.toml Cargo.lock)
name=screenlob-$version
rm -rf "${out:?}/$name"
mkdir -p "$out/$name/extension"

"$root/extension/tools/build.sh" >/dev/null
python3 -m zipfile -e "$root"/extension/build/screenlob@*.zip "$out/$name/extension"
glib-compile-schemas --strict "$out/$name/extension/schemas"
strip --strip-debug -o "$out/$name/screenlob" "$engine"
cp "$root"/packaging/{install.sh,uninstall.sh,common.sh,CZYTAJ.txt} "$root"/LICENSE* "$out/$name/"
echo "$version (silnik $revision)" >"$out/$name/VERSION"

# The same files give the same archive, and nobody's name is in it.
tar -C "$out" --owner=0 --group=0 --numeric-owner --sort=name \
    --mtime="@$(git -C "$root" log -1 --format=%ct)" -cf - "$name" | gzip -9n >"$out/$name.tar.gz"
(cd "$out" && ls -l "$name.tar.gz" && sha256sum "$name.tar.gz")
