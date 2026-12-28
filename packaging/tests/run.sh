#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-only
# Tests a finished archive: throwaway homes, hidden Shells, pretend TVs.
#
#   packaging/tests/run.sh ARCHIVE [FOLDER [NAME...]]
root=$(cd "$(dirname "$0")/../.." && pwd)
# dconf as on a real computer, in the throwaway home and on its own bus.
export ARCHIVE BARE=1 PIPEWIRE=1 BACKEND=dconf PYTHONDONTWRITEBYTECODE=1
ARCHIVE=$(readlink -f "$1")
out=${2:-$(mktemp -d)}
shift $(($# < 2 ? $# : 2))
[ $# -gt 0 ] || set -- $(cd "$root/packaging/tests" && ls test_*.py)

declare -A jobs
for test in "$@"; do
    name=${test%.py}
    mkdir -p "$out/$name"
    LANG=en_US.UTF-8 timeout 110 "$root/extension/tests/hidden-shell.sh" "$out/$name" \
        python3 "$root/packaging/tests/$name.py" >"$out/$name/output.log" 2>&1 </dev/null &
    jobs[$name]=$!
done

failed=0
for name in "${!jobs[@]}"; do
    wait "${jobs[$name]}" || failed=1
    echo "== $name"
    sed -n '/^ok /p; /^FAIL /,/^A connection/p' "$out/$name/output.log"
done
echo "Logs: $out"
exit $failed
