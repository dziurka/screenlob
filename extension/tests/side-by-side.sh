#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-only
# Runs tests at the same time, each in a hidden Shell of its own, and tells how they went.
#
#   tests/side-by-side.sh FOLDER SECONDS FILE...
#
# Logs and pictures are left in FOLDER. A test that takes longer than SECONDS is stopped.
here=$(cd "$(dirname "$0")" && pwd)
out=$1
seconds=$2
shift 2
export LANG=en_US.UTF-8 PYTHONDONTWRITEBYTECODE=1

jobs=()
for test in "$@"; do
    folder=$out/$(basename "$test" .py)
    mkdir -p "$folder"
    timeout "$seconds" "$here/hidden-shell.sh" "$folder" python3 "$test" \
        >"$folder/output.log" 2>&1 </dev/null &
    jobs+=($!)
done

failed=0
for job in "${jobs[@]}"; do
    name=$(basename "$1" .py)
    shift
    wait "$job"
    status=$?
    echo "== $name"
    sed -n '/^ok /p; /^FAIL /,/^A connection/p' "$out/$name/output.log"
    [ $status -eq 0 ] || failed=1
    if [ $status -eq 124 ]; then
        echo "FAIL  $name: stopped, as it took too long"
    elif [ $status -ne 0 ] && ! grep -q '^FAIL ' "$out/$name/output.log"; then
        echo "FAIL  $name: ended with $status"
        tail -n 5 "$out/$name/output.log"
    fi
done
echo "Logs: $out"
exit $failed
