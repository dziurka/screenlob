# The engine

Screenlob has two parts. The extension is the menu in GNOME. The engine is a Rust program that finds TVs, captures the screen and sends the picture. The extension talks to it over D-Bus, but you can also run it from a terminal, which is handy for testing a TV.

- [Command line](#command-line)
- [D-Bus service](#d-bus-service)
- [Build and test](#build-and-test)
- [Where things are](#where-things-are)
- [Not done](#not-done)

## Command line

The installer puts the engine in `~/.local/lib/screenlob/screenlob`. The examples below call it `screenlob`. Every command has `--help`.

```sh
screenlob list                              # TVs on the network
screenlob probe "Living Room"               # can it show a live screen? starts nothing on the TV
screenlob web "Living Room" --stats         # through a web page on the TV
screenlob airplay "Living Room" --stats     # through AirPlay, asks for the code on the TV once
screenlob cast "Living Room" --stats        # through Google Cast, add --audio for sound
```

The first time, it asks which screen to show and remembers the answer. `--choose` asks again. Ctrl+C stops the cast. `--source virtual --size 3840x2160` makes an extra monitor instead, without asking. `RUST_LOG=screenlob=debug` in front of a command logs the Cast control messages, with keys and page addresses hidden. For AirPlay it logs only events and errors.

### Web page

The TV opens a page and gets the picture over WebRTC, as in a video call, so there's no buffer of several seconds. This has the least delay. The page is in [`receiver/`](../receiver), and [receiver.md](receiver.md) explains it. `screenlob web` without a TV prints an address with a random code that any browser on your network can open.

If the Screenlob app doesn't start on your TV, try `--receiver dashcast`.

The bitrate is at most 6 Mbit/s for VP8, the only codec the Samsung S90F takes this way. At 20 Mbit/s the TV couldn't decode big pictures fast enough, and the delay grew to over a second.

With `--receiver dashcast` the TV runs [DashCast](https://github.com/madmod/dashcast), a public Cast app kept by volunteers. The engine then serves the page itself on TCP port 8770, only to that TV and at an address with a random code. If the port is taken, the D-Bus service picks another. `screenlob web` stops with an error, and you can give it a different one with `--port`. The Screenlob app doesn't use this port. Its picture comes over UDP port 60001, or a random one if that's taken, and then the log says so.

### AirPlay

The TV shows each picture `--delay` milliseconds after it was captured, 40 by default, and plays the sound `--sound-delay` milliseconds after, 200 by default. On the S90F the delay felt about the same at 40 and at 100, so the TV seems to add its own. Pairing is remembered in `~/.local/state/screenlob/airplay.json`.

Apple TVs and Macs need their own kind of session, in `airplay/appletv.rs`. It has only run against `tools/fake_airplay.py --apple`, never a real one. There is no FairPlay. If an Apple receiver seems to want it, the cast ends. D-Bus gives the reason `not_supported`, and the command line prints the error.

To build an engine without AirPlay, use `cargo build --release --no-default-features`. Add `--features airplay` to leave out only the part for Apple's receivers.

### Google Cast

This is the live mirroring protocol that browsers use, not the default media receiver, which buffers for seconds. `--delay` is what the engine asks of the TV, 120 ms by default. Raise it if the picture stutters. `--auto-delay` looks for the shortest one that works, but nobody has tried that on a real TV. See [latency.md](latency.md).

### Moonlight

`screenlob moonlight` serves the screen to the [Moonlight](https://moonlight-stream.org) app, as Sunshine does. Quit Sunshine first, because both use ports 47984 to 48010. It sends the picture only, without sound, keyboard or mouse. It has only run against `tools/fake_moonlight.py`, not the real app. The menu doesn't use it.

## D-Bus service

`screenlob serve` waits on the session bus as `io.github.dziurka.Screenlob.Engine1`. It casts to one TV at a time, asks for the PIN, switches between the extra desktop, a copy and one window, and reconnects for 30 seconds when the TV goes away. The bus starts it when it's needed, and it ends after a minute without work. To see what it offers:

```sh
busctl --user introspect io.github.dziurka.Screenlob.Engine1 /io/github/dziurka/Screenlob/Engine1
```

## Build and test

These run cargo in a container and need only Docker:

```sh
./dev build --release
./dev test
./dev clippy --all-targets
```

To run the engine you also need GStreamer with the PipeWire plugin and an encoder: VA or x264 for H.264, VA or VPX for VP8. The web page on the S90F needs VP8.

To make the archive that people install, you need `gnome-extensions`, `glib-compile-schemas`, `python3` and `strip` on your computer, and a git clone of the repository. The archive ends up in `target/package/`.

```sh
packaging/build.sh target/release/screenlob
```

`tools/fake_tv.py` pretends to be a TV and needs the Python module `cryptography`. It checks the protocol, measures when pictures arrive, and can lose packets or stall:

```sh
tools/fake_tv.py --loss 3 --out /tmp/video.h264
screenlob cast 127.0.0.1:18009 --source test --stats
```

## Where things are

All of this is in `src/`.

- `cast/`: the Google Cast control channel and Cast Streaming, after the documents and code of [Open Screen](https://chromium.googlesource.com/openscreen/+/HEAD/cast/).
- `web/`: the page's side of the engine, with WebRTC from [str0m](https://github.com/algesten/str0m).
- `airplay/`: pairing, the encrypted control channel, picture and sound. The formats follow [omarchy-airplay](https://github.com/jonspinks/omarchy-airplay), and the part for Apple's receivers follows [RustPlay](https://github.com/alvarilloo/rustplay).
- `moonlight/`: formats after [Moonshine](https://github.com/hgaiser/moonshine) and [moonlight-common-c](https://github.com/moonlight-stream/moonlight-common-c).
- `cli/`: the commands.
- `service/` is the D-Bus interface, `engine/` runs one cast from start to stop, and `tv.rs` keeps the TVs it knows.
- `media.rs` is the GStreamer pipeline from capture to encoded frames. It knows nothing about the protocols.
- `capture.rs` gets the picture from the desktop portal, or straight from GNOME Shell: a virtual monitor, an existing monitor or one window. It can also make a test picture.
- `page.rs` opens the page on the TV and talks to it, and `sound.rs` makes the extra sound output.
- `rate.rs` controls the bitrate, and `delay.rs` looks for the shortest delay that works (`cast --auto-delay`). Both are only for Google Cast.

Key frames are rare: at the start, when the TV asks for one, and with VA every 1024 frames. In between, each frame builds on the one before, so lost ones are sent again. When the network falls behind, pictures are skipped before the encoder.

## Not done

- The engine doesn't check the TV's signed identity, so another device on the network could pose as your TV.
- Encoding on NVIDIA cards is written, but has never been run.
- [known-issues.md](known-issues.md) lists the bugs that are known but not fixed.
