#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-only
# Runs tests at the same time, each in a hidden Shell of its own, and tells how they went.
#
#   tests/side-by-side.sh FOLDER SECONDS FILE...
#
# Logs and pictures are left in FOLDER. A test that takes longer than SECONDS is stopped.
#
# Linux gives each user only so many file watches (fs.inotify.max_user_instances, often 128),
# and a desktop needs most of them. Without one, the hidden Shell looks for changed settings
# every 5 seconds only. That is why no more than AT_ONCE tests run at the same time.
here=$(cd "$(dirname "$0")" && pwd)
out=$1
seconds=$2
at_once=${AT_ONCE:-4}
shift 2
export LANG=en_US.UTF-8 PYTHONDONTWRITEBYTECODE=1

jobs=()
for test in "$@"; do
    while [ "$(jobs -rp | wc -l)" -ge "$at_once" ]; do sleep 0.2; done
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
    if grep -qs '(gnome-shell:.*Failed to create file monitor' "$out/$name/shell.log"; then
        echo "NOTE  $name: no file watch was left for the Shell, so this was slow"
    fi
    if [ $status -eq 124 ]; then
        echo "FAIL  $name: stopped, as it took too long"
    elif [ $status -ne 0 ] && ! grep -q '^FAIL ' "$out/$name/output.log"; then
        echo "FAIL  $name: ended with $status"
        tail -n 5 "$out/$name/output.log"
    fi
done
echo "Logs: $out"
exit $failed
