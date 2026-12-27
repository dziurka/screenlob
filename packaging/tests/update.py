# SPDX-License-Identifier: GPL-3.0-only
"""An update from a version that still had the old names, in the middle of a cast.

The old archive is looked for next to the new one.
"""
import os
import subprocess
import time
from pathlib import Path

import package
from package import EXTENSION, HOME, SERVICE, STATE, driver, run, wait_state
from tvs import Tv

OLD_UUID = 'screenlob@screenlob.org'
OLD_BUS = 'org.screenlob.Engine1'
OLD_EXTENSION = EXTENSION.parent / OLD_UUID
OLD_SERVICE = SERVICE.parent / f'{OLD_BUS}.service'
tv = Tv('Pretend TV')


def old_names(shell, on):
    """The helpers look for the extension by its name."""
    before, after = (driver.UUID, OLD_UUID) if on else (OLD_UUID, NEW_UUID)
    driver.HELPERS = driver.HELPERS.replace(before, after)
    driver.UUID = after
    driver.SCHEMAS = EXTENSION.parent / after / 'schemas'


NEW_UUID = driver.UUID


def old_state(shell):
    return shell.js('T.ext._caster.state.state')


def tests(version):
    archive = Path(os.environ['ARCHIVE']).with_name(f'screenlob-{version}.tar.gz')

    def test_old_version(shell):
        folder = HOME / 'old'
        folder.mkdir()
        subprocess.run(['tar', '-xzf', archive, '-C', folder, '--strip-components=1'], check=True)
        assert run(folder / 'install.sh').returncode == 0
        old_names(shell, True)
        shell.start()
        shell.setting('protocol', 'cast')
        shell.setting('position', 'left')
        time.sleep(1)
        tv.switch_on()
        shell.open_menu()
        shell.click('Pretend TV')
        shell.click('Copy of the screen')
        shell.wait(lambda: old_state(shell) == 'casting', 'the old engine to cast', 15)
        assert OLD_SERVICE.exists() and OLD_EXTENSION.exists()

    def test_update(shell):
        pid = subprocess.check_output(['pgrep', '-f', f'^{package.ENGINE}/screenlob'], text=True)
        # "sound-before" is there only while the sound plays on the TV.
        known = {p.name for p in STATE.iterdir()} - {'sound-before'}
        assert 'tvs.json' in known, known
        package.unpack()
        result = run(HOME / 'unpacked/install.sh')
        assert result.returncode == 0 and 'Updated: Screenlob' in result.stdout, result
        assert not Path(f'/proc/{pid.strip()}').exists(), 'the old engine still runs'
        assert not OLD_SERVICE.exists() and not OLD_EXTENSION.exists()
        assert SERVICE.exists() and EXTENSION.exists()
        enabled = shell.gsettings('get', 'org.gnome.shell', 'enabled-extensions')
        assert enabled.count(NEW_UUID) == 1 and OLD_UUID not in enabled, enabled
        kept = {p.name for p in STATE.iterdir()}
        assert known <= kept and 'sound-before' not in kept, (known, kept)
        assert 'cast-1' in (STATE / 'tvs.json').read_text()

    def test_after_login(shell):
        shell.kill()
        old_names(shell, False)
        shell.start()
        assert shell.setting('position') == "'left'"
        assert shell.setting('protocol') == "''", 'moved to the TV'
        assert "'choice': <'cast'>" in shell.setting('tv-connections')
        assert shell.banners() is True
        shell.open_menu()
        shell.see('Remembered: Copy of the screen')
        shell.click('Pretend TV')
        wait_state(shell, 'casting', 15, protocol='cast', mode='mirror')
        shell.click('Stop Casting')

    def test_log(shell):
        # The User Themes extension misses the old folder until the next login.
        complaints = shell.complaints(f'{OLD_UUID}/stylesheet.css')
        assert not complaints, '\n'.join(complaints)

    try:
        driver.main({f.__name__: f for f in
                     (test_old_version, test_update, test_after_login, test_log)})
    finally:
        tv.switch_off()
