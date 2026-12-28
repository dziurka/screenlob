# Updating without logging out

GNOME reads the code of an extension once per login. So what GNOME reads is a small
loader that stays the same, and the real extension sits in a folder of its own for
every build. The loader swaps one for the other.

## Files

```
~/.local/share/gnome-shell/extensions/screenlob@dziurka.github.io/
    metadata.json       for GNOME; replaced by every update, read at login
    extension.js        the loader, never changes
    prefs.js            the loader of the preferences, never changes
    current             which build to run
    running             which build runs, or ran last; the loader writes it
    v/
        0.5.0-1a2b3c4d/     one whole build
            metadata.json   the version and name that are shown
            extension.js  prefs.js  stylesheet.css
            lib/  ui/  prefs/  icons/  schemas/  locale/  LICENSE
        0.4.9-99aa88bb/     the one before
```

There is no `schemas`, `locale` or `stylesheet.css` at the top.

The name of a build is its version, a dash and the first 8 hex digits of a SHA-256 over
its files. `packaging/build.sh` makes it; the archive has the same tree under
`extension/`, with one build in `v/` and a `current` that names it. The sum is there
because GNOME never reads a file twice: other code has to have another name, also when
it is the same version built again.

## `current`

UTF-8 text, one build name per line, best first, each line ended by `\n`:

```
0.5.0-1a2b3c4d
0.4.9-99aa88bb
```

- The first line is the build to run. The others are what to go back to, at login too.
- A name matches `^[0-9]+\.[0-9]+\.[0-9]+-[0-9a-f]{8}$`. The loader is less strict, as it
  has to understand later versions too: it takes the first word of a line if that starts
  with a digit and has only letters, digits and `. _ + ~ -`. Other lines are skipped.
- At most three lines, each name once.

## What an update does, in this order

1. Copy everything new next to the old: the extension to
   `~/.local/share/gnome-shell/screenlob.new`, the engine to `~/.local/lib/screenlob/.new`.
   Write the new `current` there too: the new name, the one in `running`, then the old
   lines, without doubles, at most three. From here on there are only renames.
2. Replace the engine and the D-Bus service file. The engine that is running goes on; do
   not stop it.
3. Move the new build to `v/NAME`. If that is there already, leave it alone: it is the
   same. Then replace the top `metadata.json`, `extension.js` and `prefs.js`.
4. Replace `current`. This starts the swap, so it comes last. The one in `running` is known to work, however many updates did not.
5. Remove the folders in `v/` that neither `current` nor `running` names. The
   build that runs is in `current` too, unless a swap has finished since step 4.

An update never removes the folder of the extension, and never switches it off and on.

After an uninstall in the same session GNOME still has the loader. A new installation
writes `current` and then enables the extension; the loader reads `current` each time.

## Whether a login is still needed

The top `metadata.json` has `"screenlob-loader": 1`. GNOME tells what it has loaded:

```
gdbus call --session --dest org.gnome.Shell.Extensions \
    --object-path /org/gnome/Shell/Extensions \
    --method org.gnome.Shell.Extensions.GetExtensionInfo screenlob@dziurka.github.io
```

- `'screenlob-loader': <1.0>` in the answer: no logout, the steps above are enough.
- An answer without it: 0.4.0 or older is running. Stop the engine, replace everything
  and ask for one last logout.
- An empty answer: GNOME has not seen the extension in this session (first installation).

The top `metadata.json` keeps `version-name`: 0.4.0 looks there to see that it was
replaced. If the loader ever has to change, the number goes up, and that update needs a
login again.

`uninstall.sh` finds the settings schema in `v/NAME/schemas`, with the first name in
`current`; 0.4.0 and older have it in `schemas` at the top.

## Between the loader and a build

Both default classes are made like GNOME makes them, with `metadata`, `dir` and `path` of
the build. Besides `enable()` and `disable()`, which may be async, a build can have:

- `readyToSwap()`: resolves when it may be replaced, so not during a cast and not while
  its menu is open. By then it has ended the idle engine, and D-Bus starts the new one.
- `swapFailed(error)`: another build was tried, and this one is back.

The loader enables the build that ran before when the screen is unlocked, and only then
looks for a newer one, because a cast can go on behind the lock.

GNOME switches an extension off and on again in one go when another one is switched off.
A build then starts only when `disable()` of the one before is done, or after 10 seconds.

A build whose `enable()` is not done after 10 seconds counts as one that does not work. If
it ends later all the same, the loader calls `disable()` once more, so that has to work
twice.

If no build in `current` starts, the loader tries the one in `running`. If that does not
work either, it waits for the next installation. GNOME is not told, because it would then
leave the extension off until the next login.

The preferences are those of the build in `running`, and only without it those of the
first one in `current` that opens. After an update that did not work, they so belong to
the version that is there.

The loader waits 300 ms after a change of `current`. A build that did not start is not
tried again before the next login, as GNOME would not read it anew.

Every GObject class of a build has the name of the build in its type name, with `_` for
the dots, because GNOME keeps the types of old builds until the next login.
