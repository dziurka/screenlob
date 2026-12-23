# Packaging

One archive with the engine, the extension and an installer for the current
user. No root, nothing outside the home folder.

```sh
./dev build --release
packaging/build.sh target/release/screenlob     # target/package/screenlob-0.2.tar.gz
packaging/tests/run.sh target/package/screenlob-0.2.tar.gz
```

The user unpacks it and runs `./install.sh`, also to update. The installer
checks GNOME, the processor, libraries and GStreamer elements first, and names
the missing Solus packages instead of installing them. To remove everything,
settings included: "Remove…" in the preferences, or
`~/.local/lib/screenlob/uninstall.sh`.

`RECEIVER=ID packaging/build.sh …` makes the engine use our own Cast receiver,
once it is registered. Without it the TV opens the page with DashCast.

The archive has `credits.txt`, written by `tools/credits.py`: run that again
when the engine's dependencies change.

## In one line, after publication

`install.sh` also works on its own. It then downloads `SHA256SUMS` and the
archive named in it, checks the sum and installs. This is switched off as long
as `RELEASES` at the top of the script is empty. To switch it on:

1. Set `RELEASES` to `https://github.com/dziurka/screenlob/releases/latest/download`.
2. Build, and attach the archive, `SHA256SUMS` and `install.sh` from
   `target/package` to the release.
3. The command for people:
   `curl -fsSL https://github.com/dziurka/screenlob/releases/latest/download/install.sh | bash`

To try it before that, serve `target/package` on 127.0.0.1 and set
`SCREENLOB_RELEASES=http://127.0.0.1:PORT`. The test `test_download.py` does.

The tests install the archive in throwaway homes and cast to pretend TVs from a
hidden GNOME Shell with its own buses, dconf, PipeWire and network, so they
cannot touch your session or a real TV. The browser test needs Firefox.

Log of the engine: `journalctl --user -b -t screenlob`.
