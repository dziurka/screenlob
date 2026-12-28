# SPDX-License-Identifier: GPL-3.0-only
"""From 0.4.0, which GNOME has in its memory, to the loader: one last login."""
import time

import package
from package import EXTENSION, HOME, driver, run, wait_state
from tvs import Tv

tv = Tv('Pretend TV')


def test_old_version(shell):
    folder = HOME / 'old'
    package.unpack(folder, '0.4.0')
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
    assert result.returncode == 0 and 'Updated in your home folder' in package.said(result), result
    assert 'needed only this once' in package.said(result)
    assert not package.engine_runs(shell) and shell.banners() is True
    assert not (EXTENSION / 'schemas').exists(), 'nothing is left of the old one'
    shell.close_menu()
    shell.open_menu()
    shell.see('Screenlob was updated. Log out and back in to finish.')


def test_after_login(shell):
    shell.kill()
    shell.start()
    assert shell.running_build() == driver.build().name
    assert shell.setting('position') == "'left'"
    shell.open_menu()
    shell.see('Remembered: Copy of the screen')
    shell.close_menu()


def test_next_update_without_login(shell):
    newer = HOME / 'newer'
    package.unpack(newer)
    name = package.relabel(newer, '1.1.0')
    result = run(newer / 'install.sh')
    assert result.returncode == 0 and 'No need to log out' in package.said(result), result
    shell.wait(lambda: shell.running_build() == name, 'the new version', 15)
    shell.open_menu()
    shell.see('Remembered: Copy of the screen')


def test_log(shell):
    # GNOME misses the folder that was replaced until the login.
    shell.check_log(f'{driver.UUID}/stylesheet.css')


try:
    driver.main(globals())
finally:
    tv.switch_off()
