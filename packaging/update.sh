#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-only
# Downloads the newest release and installs it. The Update button runs this.
# When it fails, the last line of stderr is a sentence for people to read.

here=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
code=0
"$here/install.sh" || code=$?

# In a terminal the list of what is missing is right there.
if [ "$code" -eq 3 ] && [ ! -t 1 ]; then
    printf '%s\n' "Something Screenlob needs is missing. Run ~/.local/lib/screenlob/update.sh in a terminal to see what." >&2
fi
exit "$code"
