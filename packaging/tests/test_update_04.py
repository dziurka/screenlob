# SPDX-License-Identifier: GPL-3.0-only
"""From 0.4.0, which GNOME has in its memory, to the loader: one last login."""
import os
import subprocess
import time
from pathlib import Path

import package
from package import EXTENSION, HOME, driver, run, wait_state
from tvs import Tv

tv = Tv('Pretend TV')


def test_old_version(shell):
    archive = Path(os.environ['ARCHIVE']).with_name('screenlob-0.4.0.tar.gz')
    folder = HOME / 'old'
    folder.mkdir()
    subprocess.run(['tar', '-xzf', archive, '-C', folder, '--strip-components=1'], check=True)
    assert run(folder / 'install.sh').returncode == 0
    shell.start()
    shell.setting('position', 'left')
    package.connect_by(shell, 'cast')
    time.sleep(0.5)
    tv.switch_on()
    shell.open_menu()
    shell.click('Pretend TV')
    shell.click('Copy of the screen')
    wait_state(shell, 'casting', 15)


def test_update(shell):
    package.unpack()
    result = run(HOME / 'unpacked/install.sh')
    assert result.returncode == 0 and 'Updated: Screenlob' in result.stdout, result
    assert 'for the last time' in result.stdout
    assert not package.engine_runs(shell) and shell.banners() is True
    assert not (EXTENSION / 'schemas').exists(), 'nothing is left of the old one'
    shell.close_menu()
    shell.open_menu()
    shell.see('Screenlob was updated. Log out and back in to finish.')


def test_after_login(shell):
    shell.kill()
    shell.start()
    assert package.running(shell) == driver.build().name
    assert shell.setting('position') == "'left'"
    shell.open_menu()
    shell.see('Remembered: Copy of the screen')
    shell.close_menu()


def test_next_update_without_login(shell):
    newer = HOME / 'newer'
    subprocess.run(['cp', '-r', HOME / 'unpacked', newer], check=True)
    name = package.relabel(newer, '0.9.0')
    result = run(newer / 'install.sh')
    assert result.returncode == 0 and 'need to log out' in result.stdout, result
    shell.wait(lambda: package.running(shell) == name, 'the new version', 15)
    shell.open_menu()
    shell.see('Remembered: Copy of the screen')


def test_log(shell):
    # GNOME misses the folder that was replaced until the login.
    complaints = shell.complaints(f'{driver.UUID}/stylesheet.css')
    assert not complaints, '\n'.join(complaints)


try:
    driver.main(globals())
finally:
    tv.switch_off()
