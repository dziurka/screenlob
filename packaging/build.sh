#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-only
# Puts the engine, the extension and the installer into one archive.
#
#   packaging/build.sh ENGINE [FOLDER]     ENGINE is the release build
#
# RECEIVER=ID uses our own Cast receiver on the TV. Without it, DashCast.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
engine=$(readlink -f "$1")
out=$(mkdir -p "${2:-$root/target/package}" && cd "${2:-$root/target/package}" && pwd)

version=$(sed -n 's/.*"version-name": "\(.*\)".*/\1/p' "$root/extension/src/metadata.json")
engine_version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n 1)
credits=${CREDITS:-$root/data/credits.txt}      # what the engine is built from
[ -f "$credits" ] || { echo "No $credits: run tools/credits.py first" >&2; exit 1; }
revision=$(git -C "$root" log -1 --format=%h -- src Cargo.toml Cargo.lock)
name=screenlob-$version
rm -rf "${out:?}/$name"
mkdir -p "$out/$name/extension"

"$root/extension/tools/build.sh" >/dev/null
python3 -m zipfile -e "$root"/extension/build/screenlob@*.zip "$out/$name/extension"
glib-compile-schemas --strict "$out/$name/extension/schemas"
strip --strip-debug -o "$out/$name/screenlob" "$engine"
cp "$root"/packaging/{install.sh,update.sh,uninstall.sh,common.sh,README.txt} "$root"/LICENSE* "$out/$name/"
receiver=${RECEIVER-}
[[ $receiver =~ ^[0-9A-F]{8}$|^$ ]] || { echo "RECEIVER is eight characters, 0-9 and A-F" >&2; exit 1; }
echo "$receiver" >"$out/$name/RECEIVER"
cp "$credits" "$out/$name/credits.txt"
echo "$version (engine $revision)" >"$out/$name/VERSION"
echo "$engine_version ($revision)" >"$out/$name/ENGINE-VERSION"

# The same files give the same archive, and nobody's name is in it.
tar -C "$out" --owner=0 --group=0 --numeric-owner --sort=name \
    --mtime="@$(git -C "$root" log -1 --format=%ct)" -cf - "$name" | gzip -9n >"$out/$name.tar.gz"
# For install.sh on its own; both are published next to the archive.
(cd "$out" && sha256sum "$name.tar.gz" >SHA256SUMS && cp "$name/install.sh" install.sh)
(cd "$out" && ls -l "$name.tar.gz" && cat SHA256SUMS)
