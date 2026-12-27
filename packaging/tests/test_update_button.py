# SPDX-License-Identifier: GPL-3.0-only
"""From the notification about a new version to the next login, with and without systemd."""
import functools
import json
import os
import re
import subprocess
import threading
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import package
from package import EXTENSION, HOME, driver

SITE = HOME / 'site'
ARCHIVE = Path(os.environ['ARCHIVE'])
CALLED = HOME / 'systemd-run.log'
SOCKET = HOME / 'run/systemd/private'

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


def release(version):
    """The archive under test once more, as a newer version."""
    folder = HOME / 'newer'
    subprocess.run(['rm', '-rf', folder], check=True)
    folder.mkdir()
    subprocess.run(['tar', '-xzf', ARCHIVE, '-C', folder], check=True)
    old, = folder.iterdir()
    new = old.rename(folder / f'screenlob-{version}')
    metadata = new / 'extension/metadata.json'
    metadata.write_text(re.sub(r'("version-name": )"[^"]*"', rf'\1"{version}"', metadata.read_text()))
    (new / 'VERSION').write_text(f'{version} (engine test)\n')
    name = f'{new.name}.tar.gz'
    subprocess.run(['tar', '-C', folder, '-czf', SITE / name, new.name], check=True)
    (SITE / 'SHA256SUMS').write_text(
        subprocess.check_output(['sha256sum', name], cwd=SITE, text=True))
    (SITE / 'latest').write_text(json.dumps({'tag_name': f'v{version}'}))


def titles(shell):
    return shell.js("Main.messageTray.getSources().filter(s => s.title === 'Screenlob')"
                    ".flatMap(s => s.notifications.map(n => `${n.title} ${n.body ?? ''}`))")


def installed():
    return json.loads((EXTENSION / 'metadata.json').read_text())['version-name']


def offer(shell, version):
    release(version)
    shell.setting('check-for-updates', 'false')
    shell.setting('last-update-check', '0')
    driver.time.sleep(0.5)
    shell.setting('check-for-updates', 'true')
    shell.wait(lambda: titles(shell) == [f'Screenlob {version} is available '], 'the offer')


def finish(shell, version):
    shell.js('T.press_action("Update")')
    shell.wait(lambda: any('Screenlob is updated' in t for t in titles(shell)), 'the end', 30)
    assert installed() == version
    shell.open_menu()
    shell.see('Screenlob was updated. Log out and back in to finish.')
    shell.kill()
    shell.start()
    shell.open_menu()
    shell.see('Looking for TVs…')
    shell.close_menu()


def test_install(shell):
    helpers = HOME / 'helpers'
    helpers.mkdir()
    (helpers / 'systemd-run').write_text(SYSTEMD_RUN)
    (helpers / 'systemd-run').chmod(0o755)
    SITE.mkdir()
    server = ThreadingHTTPServer(
        ('127.0.0.1', 0), functools.partial(SimpleHTTPRequestHandler, directory=SITE))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    address = f'http://127.0.0.1:{server.server_address[1]}'
    # The Shell passes them on.
    os.environ.update(SCREENLOB_RELEASES=address, PATH=f'{helpers}:{os.environ["PATH"]}')
    package.install(shell)
    assert os.access(package.ENGINE / 'update.sh', os.X_OK)
    shell.setting('update-address-for-tests', f'{address}/latest')


def test_without_systemd(shell):
    offer(shell, '7.1.0')
    finish(shell, '7.1.0')
    assert not CALLED.exists()


def test_bad_download(shell):
    SOCKET.parent.mkdir(exist_ok=True)
    SOCKET.touch()
    offer(shell, '7.2.0')
    (SITE / 'SHA256SUMS').write_text(f'{"0" * 64}  screenlob-7.2.0.tar.gz\n')
    shell.js('T.press_action("Update")')
    shell.wait(lambda: any('Screenlob could not be updated' in t for t in titles(shell)), 'the news', 30)
    text, = titles(shell)
    print(text)
    assert 'damaged' in text, text
    assert installed() == '7.1.0'


def test_with_systemd(shell):
    offer(shell, '7.3.0')
    finish(shell, '7.3.0')
    assert '--setenv=SCREENLOB_RELEASES=' in CALLED.read_text()


def test_log(shell):
    complaints = shell.complaints()
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
