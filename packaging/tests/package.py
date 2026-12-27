# SPDX-License-Identifier: GPL-3.0-only
"""Installs the archive into the throwaway home, the way a user does."""
import os
import re
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'extension/tests'))
import driver  # noqa: E402

HOME = driver.DIR
assert str(HOME) == os.environ['HOME'], 'only in the hidden Shell'
FOLDER = HOME / 'unpacked'
ENGINE = HOME / '.local/lib/screenlob'
SERVICE = HOME / '.local/share/dbus-1/services/io.github.dziurka.Screenlob.Engine1.service'
EXTENSION = driver.EXTENSION
STATE = HOME / '.local/state/screenlob'


def relabel(folder, version, change=lambda build: None):
    """Makes an unpacked archive look like another version."""
    extension = folder / 'extension'
    old, = (extension / 'v').iterdir()
    new = old.rename(old.with_name(f'{version}-{next(driver.numbers):08x}'))
    for path in (new / 'metadata.json', extension / 'metadata.json'):
        path.write_text(re.sub(r'("version-name": )"[^"]*"', rf'\1"{version}"', path.read_text()))
    change(new)
    (extension / 'current').write_text(f'{new.name}\n')
    (folder / 'VERSION').write_text(f'{version} (engine test)\n')
    return new.name


def running(shell):
    """The build that runs, and nothing before 0.5.0."""
    return shell.js('T.loader._running?.name ?? null')


def unpack(folder=FOLDER):
    folder.mkdir(exist_ok=True)
    subprocess.run(['tar', '-xzf', os.environ['ARCHIVE'], '-C', folder,
                    '--strip-components=1'], check=True)


def run(script, *args, **more):
    result = subprocess.run([script, *args], text=True, capture_output=True, **more)
    print(result.stdout, result.stderr, flush=True)
    return result


def install(shell):
    """And starts the Shell, which stands for logging out and in."""
    unpack()
    result = run(FOLDER / 'install.sh')
    assert result.returncode == 0 and 'Installed: Screenlob' in result.stdout
    shell.start()


def connect_by(shell, choice, tv='cast-1'):
    """Chooses the connection for a TV, as in the preferences."""
    shell.setting('tv-connections', f"{{'{tv}': {{'choice': <'{choice}'>}}}}")


def state(shell):
    return property_of(shell, 'State')


def property_of(shell, name):
    """What the engine says, without starting it."""
    if not engine_runs(shell):
        return None
    return shell.bus.call_sync(
        'io.github.dziurka.Screenlob.Engine1', '/io/github/dziurka/Screenlob/Engine1',
        'org.freedesktop.DBus.Properties', 'Get',
        driver.GLib.Variant('(ss)', ('io.github.dziurka.Screenlob.Engine1', name)),
        None, 0, 5000, None).unpack()[0]


def engine_runs(shell):
    return shell.bus.call_sync(
        'org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus',
        'NameHasOwner', driver.GLib.Variant('(s)', ('io.github.dziurka.Screenlob.Engine1',)),
        None, 0, 5000, None).unpack()[0]


def engine_pid(shell):
    return shell.bus.call_sync(
        'org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus',
        'GetConnectionUnixProcessID', driver.GLib.Variant('(s)', ('io.github.dziurka.Screenlob.Engine1',)),
        None, 0, 5000, None).unpack()[0]


def stop_first_engine(shell):
    """The extension starts one at login; some tests want to begin without it."""
    shell.wait(lambda: engine_runs(shell), 'the engine after login')
    os.kill(engine_pid(shell), 15)
    shell.wait(lambda: not engine_runs(shell), 'the engine to stop')


def wait_state(shell, wanted, seconds=10, **more):
    def check():
        now = state(shell) or {}
        return now.get('state') == wanted and all(now.get(k) == v for k, v in more.items())
    try:
        shell.wait(check, wanted, seconds)
    except AssertionError as error:
        raise AssertionError(f'{error}\n  engine: {state(shell)}') from None
    time.sleep(0.3)


def monitors(shell):
    return shell.js('Main.layoutManager.monitors.length')


def chosen_output():
    """The sound output picked in the settings, None for GNOME's own choice."""
    listing = subprocess.run(['pw-metadata', '0', 'default.configured.audio.sink'],
                             text=True, capture_output=True).stdout
    return listing.split('"name":"')[1].split('"')[0] if '"name":"' in listing else None


def engine_owner(shell):
    return shell.bus.call_sync(
        'org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus',
        'GetNameOwner', driver.GLib.Variant('(s)', ('io.github.dziurka.Screenlob.Engine1',)),
        None, 0, 5000, None).unpack()[0]


def browser_profile(folder):
    folder.mkdir()
    (folder / 'user.js').write_text(
        'user_pref("media.peerconnection.ice.obfuscate_host_addresses", false);\n'
        'user_pref("media.autoplay.default", 0);\n'
        'user_pref("datareporting.policy.dataSubmissionEnabled", false);\n')
