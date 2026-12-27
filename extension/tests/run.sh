#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-only
# Runs all tests, each file in a hidden Shell of its own, at the same time.
#
#   tests/run.sh [FOLDER [NAME...]]    logs and pictures are left in FOLDER
here=$(cd "$(dirname "$0")/.." && pwd)
out=${1:-$(mktemp -d)}
"$here/tools/build.sh" >/dev/null || exit 1

declare -A jobs
shift
[ $# -gt 0 ] || set -- $(cd "$here/tests" && ls test_*.py)
for test in "$@"; do
    name=${test%.py}
    test="$here/tests/$name.py"
    mkdir -p "$out/$name"
    LANG=en_US.UTF-8 timeout 100 "$here/tests/hidden-shell.sh" "$out/$name" \
        python3 "$test" >"$out/$name/output.log" 2>&1 </dev/null &
    jobs[$name]=$!
done

failed=0
for name in "${!jobs[@]}"; do
    wait "${jobs[$name]}"
    status=$?
    [ $status -eq 0 ] || failed=1
    echo "== $name"
    sed -n '/^ok /p; /^FAIL /,/^A connection/p' "$out/$name/output.log"
    [ $status -ne 124 ] || echo "FAIL  $name: stopped, as it took too long"
done
echo "Logs: $out"
exit $failed
