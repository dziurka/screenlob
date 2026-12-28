# SPDX-License-Identifier: GPL-3.0-only
"""Installs the archive into the throwaway home, the way a user does."""
import functools
import os
import re
import subprocess
import sys
import threading
import time
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'extension/tests'))
import driver  # noqa: E402

HOME = driver.DIR
assert str(HOME) == os.environ['HOME'], 'only in the hidden Shell'
FOLDER = HOME / 'unpacked'
ENGINE = HOME / '.local/lib/screenlob'
NAME = 'io.github.dziurka.Screenlob.Engine1'
SERVICE = HOME / f'.local/share/dbus-1/services/{NAME}.service'
EXTENSION = driver.EXTENSION
STATE = HOME / '.local/state/screenlob'
ARCHIVE = Path(os.environ['ARCHIVE'])

# What systemd-run was called with.
CALLED = HOME / 'systemd-run.log'
# Starts the script as the user's systemd would: with nothing from the caller but
# what it was told, and with the output where it was told.
SYSTEMD_RUN = f'''#!/bin/bash
printf '%s\\n' "$@" >>{CALLED}
pass=(HOME="$HOME" PATH="$PATH" XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR")
while [[ $1 == --* ]]; do
    case $1 in
    --setenv=*) pass+=("${{1#--setenv=}}") ;;
    --property=StandardError=truncate:*) log=${{1#*truncate:}} ;;
    esac
    shift
done
exec env -i "${{pass[@]}}" "$@" >/dev/null 2>"$log"
'''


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


def unpack(folder=FOLDER, version=None):
    """The archive under test, or an older one that is next to it."""
    archive = ARCHIVE.with_name(f'screenlob-{version}.tar.gz') if version else ARCHIVE
    folder.mkdir(exist_ok=True)
    subprocess.run(['tar', '-xzf', archive, '-C', folder, '--strip-components=1'], check=True)


def serve(folder):
    """A web server for the files in it, on this computer. Returns its address."""
    server = ThreadingHTTPServer(
        ('127.0.0.1', 0), functools.partial(SimpleHTTPRequestHandler, directory=folder))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f'http://127.0.0.1:{server.server_address[1]}'


def write_sums(folder, name):
    (folder / 'SHA256SUMS').write_text(
        subprocess.check_output(['sha256sum', name], cwd=folder, text=True))


def pretend_systemd_run():
    """Puts it into a folder for PATH, which is returned."""
    helpers = HOME / 'helpers'
    helpers.mkdir()
    (helpers / 'systemd-run').write_text(SYSTEMD_RUN)
    (helpers / 'systemd-run').chmod(0o755)
    return helpers


def pretend_systemd():
    """From now on the extension finds the user's systemd."""
    socket = HOME / 'run/systemd/private'
    socket.parent.mkdir(exist_ok=True)
    socket.touch()


def run(script, *args, **more):
    result = subprocess.run([script, *args], text=True, capture_output=True, **more)
    print(result.stdout, result.stderr, flush=True)
    return result


def said(result):
    """Without the line breaks, which depend on what is in the lines."""
    return ' '.join(result.stdout.split())


def install(shell):
    """And starts the Shell, which stands for logging out and in."""
    unpack()
    result = run(FOLDER / 'install.sh')
    assert result.returncode == 0 and 'Installed in your home folder' in said(result)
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
    return call(shell, NAME, 'org.freedesktop.DBus.Properties', 'Get', '(ss)', NAME, name)


def ask_bus(shell, method):
    """Something about the engine that the bus knows."""
    return call(shell, 'org.freedesktop.DBus', 'org.freedesktop.DBus', method, '(s)', NAME)


def call(shell, name, interface, method, types, *args):
    return shell.bus.call_sync(
        name, '/' + name.replace('.', '/'), interface, method,
        driver.GLib.Variant(types, args), None, 0, 5000, None).unpack()[0]


def engine_runs(shell):
    return ask_bus(shell, 'NameHasOwner')


def engine_pid(shell):
    return ask_bus(shell, 'GetConnectionUnixProcessID')


def engine_owner(shell):
    return ask_bus(shell, 'GetNameOwner')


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


def chosen_output():
    """The sound output picked in the settings, None for GNOME's own choice."""
    listing = subprocess.run(['pw-metadata', '0', 'default.configured.audio.sink'],
                             text=True, capture_output=True).stdout
    return listing.split('"name":"')[1].split('"')[0] if '"name":"' in listing else None
