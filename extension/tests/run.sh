#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-only
# Runs all tests, each file in a hidden Shell of its own, at the same time.
#
#   tests/run.sh [FOLDER [NAME...]]    logs and pictures are left in FOLDER
here=$(cd "$(dirname "$0")/.." && pwd)
out=${1:-$(mktemp -d)}
"$here/tools/build.sh" >/dev/null || exit 1
shift
[ $# -gt 0 ] || set -- $(cd "$here/tests" && ls test_*.py)
set -- "${@%.py}"
set -- "${@/#/"$here/tests/"}"
exec "$here/tests/side-by-side.sh" "$out" 100 "${@/%/.py}"
