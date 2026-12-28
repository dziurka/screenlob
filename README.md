<p align="center"><img src="docs/images/icon.png" alt="" width="128"></p>

# Screenlob

**Use your TV as a wireless second monitor for GNOME.** Drag windows onto it and keep working on a bigger screen.

You can also just cast to it. Put your whole screen on the TV, or a single window with a video, and the sound plays there too. The button is in Quick Settings, next to Wi-Fi and Bluetooth.

![Screenlob in GNOME Quick Settings: choosing Extra desktop turns the TV on as a second monitor, and two windows are dragged from the laptop onto it.](docs/images/screenlob.webp)

## What it does

You pick one of three things to show:

- **Extra desktop**: an empty monitor above your own screen. Drag windows onto it.
- **Copy of the screen**: whatever is on your computer. Notifications are muted while it's on, so nobody reads your messages from the couch.
- **One window**: a video player, say, or a presentation. Nobody sees the rest.

The sound can stay on the computer if you prefer. If the connection drops, Screenlob keeps trying for 30 seconds, and the windows on your extra desktop stay where they were.

<p align="center">
  <img src="docs/images/menu-what.png" width="360" alt="The Cast menu asks what to show on Living Room TV: Extra desktop, Copy of the screen or One window.">
  <img src="docs/images/menu-casting.png" width="360" alt="The menu while casting: buttons for Desktop, Copy and Window, the sound, the connection and Stop Casting.">
</p>

## Will it work for me?

You need:

- GNOME 50 or 51
- a computer with an x86_64 processor (Intel or AMD)
- a TV with Google Cast or AirPlay, on the same network as the computer

| TV | Tested | Result |
| --- | --- | --- |
| Samsung S90F | December 2026 | **Works**: all three modes, and sound |

That's the only TV I've tested. I don't know how it does on others, so if you try yours, please [tell me how it went](https://github.com/dziurka/screenlob/issues/new?template=tv-report.yml), even if it didn't work at all. One good report puts a TV in the table as **Works**. When a second person says the same, it becomes **Confirmed**.

Apple TV support is experimental. Nobody has tried it on a real Apple TV yet, and some may refuse the connection. If you have one, I'd really like to hear what happens.

## Install

```sh
curl -fsSL https://github.com/dziurka/screenlob/releases/latest/download/install.sh | bash
```

When it's done, follow the steps it prints, or log out and back in once.

Everything goes into your home folder, so it doesn't need your password. If your system lacks something, the installer tells you what and changes nothing. Later updates come as a notification, and you don't have to log out for them. If you'd rather read the script before running it, the [guide](docs/guide.md#install) shows how.

## Use it

1. Turn the TV on.
2. Open the menu in the top right corner of the screen and click the arrow next to **Cast**.
3. Pick your TV, then what to show.

When you're done, open the same menu and click **Stop Casting**.

The [guide](docs/guide.md) covers settings and troubleshooting.

## Remove

Click **Remove…** at the bottom of **Casting Settings**, or run:

```sh
~/.local/lib/screenlob/uninstall.sh
```

Both remove the program, its settings and the TVs it remembers.

## If Screenlob isn't for you

- [Luch](https://github.com/Luch-stream/luch-linux) works on any Linux desktop. It also plays files and web videos, and has its own app for Android TV.
- [FluxCast](https://github.com/IlyaP358/fluxcast) streams to TVs over Miracast, mainly from Hyprland and similar desktops.
- [GNOME Network Displays](https://gitlab.gnome.org/GNOME/gnome-network-displays) is GNOME's own app for Miracast and Chromecast.

## Help and ideas

If something is broken, [report it](https://github.com/dziurka/screenlob/issues/new/choose) with your TV's model, your GNOME version and the [log](docs/guide.md#get-the-log). Ideas and questions go to [Discussions](https://github.com/dziurka/screenlob/discussions).

If the menu isn't in your language, or reads badly in it, you can [add or fix a translation](CONTRIBUTING.md#translations). For changes to the code, read [CONTRIBUTING.md](CONTRIBUTING.md) first. [docs/engine.md](docs/engine.md) explains how to build it, how it works and what isn't done yet.

## What it is for

Screenlob is for showing your own screen on your own devices. It does not play or unlock protected films.

Cast only on a network you trust. Screenlob does not check that a TV is genuine, so another device on the same network could pretend to be your TV and receive your picture and sound.

## License

[GPL 3](LICENSE), and only that version (GPL-3.0-only). This program comes with absolutely no warranty. Screenlob builds on other people's open source work, listed in [credits.txt](data/credits.txt).

Screenlob is an independent project. It is not affiliated with, authorized or endorsed by Google, Apple or Samsung. It is not an official GNOME project either.

Google Cast and Chromecast are trademarks of Google LLC. AirPlay and Apple TV are trademarks of Apple Inc. Samsung is a trademark of Samsung Electronics Co., Ltd. GNOME is a trademark of the GNOME Foundation.
