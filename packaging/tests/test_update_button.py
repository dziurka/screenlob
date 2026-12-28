# SPDX-License-Identifier: GPL-3.0-only
"""From the notification about a new version to the one that runs, with and without systemd."""
import json
import os
import subprocess
import time

import package
from package import ARCHIVE, CALLED, EXTENSION, HOME, driver

SITE = HOME / 'site'

def release(version):
    """The archive under test once more, as a newer version."""
    folder = HOME / 'newer'
    subprocess.run(['rm', '-rf', folder], check=True)
    folder.mkdir()
    subprocess.run(['tar', '-xzf', ARCHIVE, '-C', folder], check=True)
    old, = folder.iterdir()
    new = old.rename(folder / f'screenlob-{version}')
    package.relabel(new, version)
    name = f'{new.name}.tar.gz'
    subprocess.run(['tar', '-C', folder, '-czf', SITE / name, new.name], check=True)
    package.write_sums(SITE, name)
    (SITE / 'latest').write_text(json.dumps({'tag_name': f'v{version}'}))


def titles(shell):
    return [title for title, *_ in shell.notices()]


def installed():
    return json.loads((EXTENSION / 'metadata.json').read_text())['version-name']


def offer(shell, version):
    release(version)
    shell.setting('check-for-updates', 'false')
    shell.setting('last-update-check', '0')
    time.sleep(0.5)
    shell.setting('check-for-updates', 'true')
    shell.wait(lambda: titles(shell) == [f'Screenlob {version} is available'], 'the offer')


def finish(shell, version):
    shell.js('T.press_action("Update")')
    shell.wait(lambda: 'Screenlob is updated' in titles(shell), 'the end', 30)
    assert installed() == version
    assert shell.running_build().startswith(f'{version}-'), 'without a new login'
    shell.open_menu()
    shell.see('Looking for TVs…')
    shell.close_menu()


def test_install(shell):
    SITE.mkdir()
    address = package.serve(SITE)
    # The Shell passes them on.
    os.environ.update(SCREENLOB_RELEASES=address, PATH=f'{package.pretend_systemd_run()}:{os.environ["PATH"]}')
    package.install(shell)
    assert os.access(package.ENGINE / 'update.sh', os.X_OK)
    shell.setting('update-address-for-tests', f'{address}/latest')


def test_without_systemd(shell):
    offer(shell, '7.1.0')
    finish(shell, '7.1.0')
    assert not CALLED.exists()


def test_bad_download(shell):
    package.pretend_systemd()
    offer(shell, '7.2.0')
    (SITE / 'SHA256SUMS').write_text(f'{"0" * 64}  screenlob-7.2.0.tar.gz\n')
    shell.js('T.press_action("Update")')
    shell.wait(lambda: 'Screenlob could not be updated' in titles(shell), 'the news', 30)
    (_title, text, _buttons), = shell.notices()
    assert 'damaged' in text, text
    assert installed() == '7.1.0'


def test_with_systemd(shell):
    offer(shell, '7.3.0')
    finish(shell, '7.3.0')
    assert '--setenv=SCREENLOB_RELEASES=' in CALLED.read_text()


def test_log(shell):
    shell.check_log()


driver.main(globals())
