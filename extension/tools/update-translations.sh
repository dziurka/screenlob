#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# Collects the texts from the code and merges them into every translation.
set -e
cd "$(dirname "$0")/.."
find src -name '*.js' | sort | xgettext --files-from=- --from-code=UTF-8 \
    --language=JavaScript --keyword=_ --keyword=ngettext:1,2 \
    --add-comments=Translators \
    --package-name=screenlob \
    --msgid-bugs-address=https://github.com/dziurka/screenlob/issues \
    --output=po/screenlob.pot
for po in po/*.po; do
    msgmerge --quiet --update --backup=none "$po" po/screenlob.pot
    printf '%s: ' "$po"
    msgfmt --check --statistics --output-file=/dev/null "$po"
done
