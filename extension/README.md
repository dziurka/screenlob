# Screenlob for GNOME

A Quick Settings tile that puts an extra desktop, a copy of the screen or one
window on a TV. For GNOME 50 and 51.

The extension only shows buttons and asks the casting engine to do the work,
over D-Bus: `io.github.dziurka.Screenlob.Engine1` on `/io/github/dziurka/Screenlob/Engine1`. The interface
is written down in [src/lib/engine.js](src/lib/engine.js). Without the engine
the menu says that it is missing.

## Finding your way in the code

| Where | What |
| --- | --- |
| `src/extension.js` | switches everything on and off |
| `src/lib/` | the engine's client, what is remembered, muting of notifications |
| `src/ui/` | the tile, the top bar label and the screens of the menu |
| `src/prefs.js`, `src/prefs/` | the preferences window |
| `po/` | translations |

## Trying it without a TV

    tools/build.sh
    gnome-extensions install --force build/screenlob@dziurka.github.io.shell-extension.zip
    # log out and in, then
    gnome-extensions enable screenlob@dziurka.github.io
    tools/fake-engine.py

The fake engine knows five TVs, and each has its own story: one works, one has
no sound, one wants a PIN, one loses the signal and one is switched off.
Changing the first one to AirPlay during a cast fails. Nothing is captured or sent.

## Tests

    tests/run.sh

They run in a hidden GNOME Shell with its own settings and D-Bus, so your
desktop does not notice. To look at every screen:

    LANG=pl_PL.UTF-8 tests/hidden-shell.sh /tmp/screenlob python3 tests/pictures.py light large

It also names every text that does not fit.

With the real engine and pretend TVs, on a network that ends in the computer:

    PIPEWIRE=1 ENGINE=../target/release/screenlob tests/hidden-shell.sh /tmp/screenlob python3 tests/with_engine.py

## Translating

`tools/update-translations.sh` collects new texts into `po/`.

## License

GPL-3.0-only, see [LICENSE](LICENSE).
