# Packaging

One archive with the engine, the extension and an installer for the current
user. No root, nothing outside the home folder.

```sh
./dev build --release
packaging/build.sh target/release/screenlob     # target/package/screenlob-0.1.tar.gz
packaging/tests/run.sh target/package/screenlob-0.1.tar.gz
```

The user unpacks it and runs `./install.sh`, also to update. The installer
checks GNOME, the processor, libraries and GStreamer elements first, and names
the missing Solus packages instead of installing them. To remove everything,
settings included: `~/.local/lib/screenlob/uninstall.sh`.

The tests install the archive in throwaway homes and cast to pretend TVs from a
hidden GNOME Shell with its own buses, dconf, PipeWire and network, so they
cannot touch your session or a real TV. The browser test needs Firefox.

Log of the engine: `journalctl --user -b -t screenlob`.
