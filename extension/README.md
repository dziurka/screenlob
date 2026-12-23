# Screenlob for GNOME

A Quick Settings tile that puts an extra desktop, a copy of the screen or one
window on a TV. For GNOME 50 and 51.

The extension only shows buttons and asks the casting engine to do the work,
over D-Bus: `org.screenlob.Engine1` on `/org/screenlob/Engine1`. The interface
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
    gnome-extensions install --force build/screenlob@screenlob.org.shell-extension.zip
    # log out and in, then
    gnome-extensions enable screenlob@screenlob.org
    tools/fake-engine.py

The fake engine knows five TVs, and each has its own story: one works, one has
no sound, one wants a PIN, one loses the signal and one is switched off.
Nothing is captured or sent.

## Tests

    tests/run.sh

They run in a hidden GNOME Shell with its own settings and D-Bus, so your
desktop does not notice. To look at every screen:

    LANG=pl_PL.UTF-8 tests/hidden-shell.sh /tmp/screenlob python3 tests/pictures.py light large

It also names every text that does not fit.

## Translating

`tools/update-translations.sh` collects new texts into `po/`.

## Licence

GPL-3.0-or-later, see [LICENSE](LICENSE).
