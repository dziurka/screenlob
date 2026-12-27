# Screenlob

Casts a GNOME screen to Google Cast devices with low delay. Also to AirPlay TVs. A Rust engine with a command line, and a service on the session bus that a GNOME extension controls.

## Use

```
screenlob list                       # devices on the network
screenlob probe "Living room"             # can it show a live screen? starts nothing on the TV
screenlob cast "Living room" --stats      # asks which screen to show, Ctrl+C stops
screenlob cast "Living room" --source virtual --size 3840x2160   # extra monitor, no dialog
```

`--delay` is the capture-to-display delay asked of the TV (120 ms by default). If the picture stutters, raise it; if it is smooth, lower it. `--auto-delay` does that by itself, but has not been tried on a real TV; see [docs/latency.md](docs/latency.md). `--audio` adds sound. `RUST_LOG=screenlob=debug` logs the whole conversation with the TV.

### Through a web page

```
screenlob web "Living room" --stats       # the TV opens the page by itself
screenlob web --stats                # prints an address to open in any browser
```

The picture goes over WebRTC, as in video calls, which browsers show without a reserve of seconds. Nothing has to be installed on the TV. The first of H.264, VP9 and VP8 that the browser takes is used, those the GPU can encode before others. If WebRTC fails, or with `--through media`, the page plays H.264 in its media player as an endless MP4. In desktop Chrome the picture is on the screen 3 to 37 ms after it arrives over WebRTC, and about 50 ms behind in the media player (2026-12-23). With `--stats` the page reports what the browser can do. No sound yet, one viewer at a time.

On the S90F (2026-12-23) the page opens and takes only VP8 over WebRTC. The cursor is nearly live there. The media player stutters badly, so it is only a last resort. The TV takes about 10 ms to decode a small 1080p picture and 30 ms for a big one, so at 20 Mbit/s animations piled up over a second of delay. At 6 Mbit/s they do not, which is why that is the default for VP8.

The page also reports every picture that is on the screen. If they come 45 ms later than at best, new ones are skipped before encoding. With a browser that was paused for 14 of every 24 ms, the delay stayed near 80 ms, where it had grown to 3.9 s in 7 s.

To open the page, the TV runs our own Cast app, whose page is in `receiver/`. It talks with the engine over the Cast connection, so the engine opens no port. Until Google has published the app, it starts only on TVs that are registered for testing; see [docs/receiver.md](docs/receiver.md). With `--receiver dashcast` the TV runs [DashCast](https://github.com/madmod/dashcast) instead, a public Cast app kept by volunteers. It learns the address of our page, which the engine then serves itself, only to the TV and only at an address with a random code.

Both `cast --audio` and `web` (unless `--no-sound`) play the sound on the TV instead of the computer. For that they add an output to the sound settings and choose it; the previous choice comes back at the end, also after a crash.

### Through AirPlay

```
screenlob airplay "Living room" --stats   # the first time, type the code that the TV shows
```

The TV shows each picture `--delay` milliseconds (40 by default) after it was captured, going by our clock, which it asks for over UDP. Pairing is remembered in `~/.local/state/screenlob/airplay.json`. If the TV drops the connection or stops taking the picture, a new session starts by itself. The sound is played on the TV as well, `--sound-delay` milliseconds (200 by default) after the computer played it; `--no-sound` leaves it on the computer. On the S90F it crackled in version 0.3 (2026-12-27). Since then the time of the sound is told smoothly and every packet is sent three times, which has not been tried on the TV yet. The picture has the full range of colours and says so, as from Apple's own devices; before that it looked washed out. Works on a Samsung S90F (2026-12-23): the delay can be felt, about the same with `--delay` 40 and 100, so the TV seems to add its own.

Apple TVs and Macs are asked for a session their own way (`airplay/appletv.rs`), after pairing as HomeKit does it. So far that has been tried only with `tools/fake_airplay.py --apple`, not with a real one. There is no FairPlay: a receiver that has no HomeKit pairing, or turns the session down, ends with the reason `not_supported`, and the log says so.

AirPlay can be left out: `cargo build --release --no-default-features` builds an engine with web and Cast only, and `--features airplay` one without the part for Apple's receivers. To take the source out as well, delete `src/airplay` and `LICENSE-omarchy-airplay` (or only `src/airplay/appletv.rs`), take the same names out of `default` in `Cargo.toml`, and run `tools/credits.py`.

### Through Moonlight

```
screenlob moonlight --stats          # then open Moonlight on the TV and start "Desktop"
```

Serves the screen to the [Moonlight](https://moonlight-stream.org) app, the way Sunshine does. The first time, Moonlight shows a PIN to type in the terminal. Quit Sunshine first: both use ports 47984 to 48010. Picture only, 8-bit H.264; no sound, keyboard or mouse yet. Tested with `tools/fake_moonlight.py`, not yet with the real app.

### As a service

`screenlob serve` waits on the session bus as `io.github.dziurka.Screenlob.Engine1` and does what the desktop says: finds TVs, casts to one at a time, asks for the PIN, switches between an extra monitor, a mirrored monitor and a single window, picks the protocol for work (short delay) or films (more delay, so that hiccups do not show), and connects again for 30 seconds when the TV goes away, while the extra monitor stays. The extra monitor has the scale of the main one, or the possible one nearest to the option `scale`. Try it with `busctl --user introspect io.github.dziurka.Screenlob.Engine1 /io/github/dziurka/Screenlob/Engine1`. With `data/io.github.dziurka.Screenlob.Engine1.service` in `/usr/share/dbus-1/services` it starts by itself when a program needs it, and it ends after a minute without work, or when the session bus goes away.

## How it works

- `cast/`: control channel, session set-up and the Cast Streaming transport. This is the live mirroring protocol browsers use (app `0F5096E8`), ported from the documents and code of [Open Screen](https://chromium.googlesource.com/openscreen/+/HEAD/cast/). The default media receiver is not used, because it buffers for seconds.
- `web/`: the page, a small web server for it, and WebRTC with [str0m](https://github.com/algesten/str0m). `page.rs` opens it on the TV and answers it. `receiver/` is the page of our own Cast app.
- `service.rs` is the bus interface, `engine.rs` one cast from start to stop over any protocol, `tv.rs` the TVs we know.
- `airplay/`: pairing, encrypted control channel and the picture stream. Formats follow [omarchy-airplay](https://github.com/jonspinks/omarchy-airplay).
- `moonlight/`: pairing, session set-up, control connection and video with parity packets. Formats follow [Moonshine](https://github.com/hgaiser/moonshine) and [moonlight-common-c](https://github.com/moonlight-stream/moonlight-common-c).
- `media.rs`: GStreamer pipeline, from capture to encoded frames. It delivers to the `FrameSink` trait and knows nothing about the protocols.
- `capture.rs`: the desktop portal, a virtual monitor made directly by GNOME Shell, or a test picture.
- `rate.rs`: bitrate control.
- `delay.rs`: finds the shortest delay that works.

Delta frames build on each other and there are no periodic key frames, so an encoded frame must be delivered. When the network falls behind, pictures are skipped before the encoder.

Not done: checking the device's signed identity, so another device on the network could pose as the TV. NVIDIA encoding is written but has not been run.

## GStreamer or ffmpeg

GStreamer. ffmpeg 9.0 has no way to capture a GNOME Wayland screen, which arrives over PipeWire. For encoding both drive the same GPU block: 240 frames of 1080p H.264 at 10 Mbit/s took 0.75 s with GStreamer and 1.0 s with ffmpeg, at the same quality (SSIM 0.990 both; UHD 630, 2026-12-22).

## Develop

`./dev build --release`, `./dev test`, `./dev clippy --all-targets` run cargo in a container, so the computer needs only Docker. Running needs GStreamer with the VA (or x264) and PipeWire plugins.

`tools/fake_tv.py` is a pretend TV that checks the protocol, measures arrival times and can lose packets or stall:

```
tools/fake_tv.py --loss 3 --out /tmp/video.h264
screenlob cast 127.0.0.1:18009 --source test --stats
```

With `--address` (an address of this computer other than 127.0.0.1) and `--browser "some-browser --options"` it also opens the page `screenlob web` tells it to.

`tools/fake_moonlight.py` is a pretend Moonlight client. It pairs, checks and saves the video, and can lose packets. Where Sunshine is running, give both a network of their own:

```
mkfifo /tmp/pin; unshare -Urnm sh -c 'ip link set lo up; exec 9<>/tmp/pin
  XDG_STATE_HOME=/tmp/host screenlob moonlight --source test </tmp/pin & sleep 1
  tools/fake_moonlight.py --state /tmp/client --pin-to /tmp/pin --loss 3 --size 1280x720x60; kill %1'
```

## Licence

GPL, version 3 only, see [LICENSE](LICENSE). The parts written after other projects also keep the licences of those, in the `LICENSE-*` files. [data/credits.txt](data/credits.txt) lists the open source software we use, with its licences; `tools/credits.py` writes it.

Project page: <https://github.com/dziurka/screenlob>
