#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-only
# Tests a finished archive: throwaway homes, hidden Shells, pretend TVs.
#
#   packaging/tests/run.sh ARCHIVE [FOLDER [NAME...]]
root=$(cd "$(dirname "$0")/../.." && pwd)
# dconf as on a real computer, in the throwaway home and on its own bus.
export ARCHIVE BARE=1 PIPEWIRE=1 BACKEND=dconf
ARCHIVE=$(readlink -f "$1")
out=${2:-$(mktemp -d)}
shift $(($# < 2 ? $# : 2))
[ $# -gt 0 ] || set -- $(cd "$root/packaging/tests" && ls test_*.py)

set -- "${@%.py}"
set -- "${@/#/"$root/packaging/tests/"}"
exec "$root/extension/tests/side-by-side.sh" "$out" 110 "${@/%/.py}"
