# SPDX-License-Identifier: GPL-3.0-only
"""The menu with the real engine and pretend TVs. Needs a built engine:

    tools/build.sh
    PIPEWIRE=1 ENGINE=target/release/screenlob tests/hidden-shell.sh FOLDER python3 tests/with_engine.py

The hidden Shell has a network of its own, so no real TV is ever found.
"""
import os
import subprocess
import sys
import time
from pathlib import Path

import driver

sys.path.insert(0, str(driver.ROOT.parent / 'packaging/tests'))
from tvs import Tv  # noqa: E402

ENGINE = Path(os.environ['ENGINE']).resolve()
PROFILE = driver.DIR / 'browser'
tv = Tv('Pretend TV', cast=True, airplay=True,
        browser=f'firefox --headless --no-remote --profile {PROFILE}')


def state(shell):
    return shell.js('T.ext._caster.state')


def wait_state(shell, wanted, seconds=30, **more):
    def check():
        now = state(shell)
        return now['state'] == wanted and all(now[k] == v for k, v in more.items())
    try:
        shell.wait(check, wanted, seconds)
    except AssertionError as error:
        raise AssertionError(f'{error}\n  engine: {state(shell)}') from None


def monitors(shell):
    return shell.js('Main.layoutManager.monitors.length')


def test_start(shell):
    PROFILE.mkdir()
    (PROFILE / 'user.js').write_text(
        'user_pref("media.peerconnection.ice.obfuscate_host_addresses", false);\n'
        'user_pref("media.autoplay.default", 0);\n'
        'user_pref("datareporting.policy.dataSubmissionEnabled", false);\n')
    shell.engine = subprocess.Popen(
        [ENGINE, 'serve'], stdout=(driver.DIR / 'engine.log').open('w'),
        stderr=subprocess.STDOUT)
    shell.wait(lambda: shell.js('T.ext._caster.engine.knowsPurposes'), 'the engine')


def test_tile_before_and_after_the_tv(shell):
    # Our own app needs Google's library, and there is no internet here.
    shell.setting('use-dashcast', 'true')
    shell.setting('remembered-tvs', "{'cast-1': ('Pretend TV', 'desktop')}")
    shell.js('T.qs.menu.open()')
    time.sleep(2)
    assert shell.js('T.tile()')[1] == 'Off'
    shell.open_menu()
    shell.see('Looking for TVs…')
    tv.switch_on()
    shell.see('Pretend TV', 10)
    assert state(shell)['state'] == 'idle'


def test_work(shell):
    shell.click('Pretend TV')
    wait_state(shell, 'casting', protocol='web', purpose='work')
    shell.see('Work')
    assert shell.js('T.tile()')[1] == 'Pretend TV'
    assert monitors(shell) == 2


def test_pin_cancelled(shell):
    shell.pick('Work', 'AirPlay')
    shell.see('Enter the PIN', 15)
    assert monitors(shell) == 2, 'the windows have to stay'
    shell.click('Cancel')
    wait_state(shell, 'casting', protocol='web', purpose='work')
    shell.see('Click to change')
    shell.see('Work')
    assert monitors(shell) == 2


def test_airplay(shell):
    shell.pick('Work', 'AirPlay')
    shell.see('Enter the PIN', 15)
    shell.js('T.type("1234")')
    wait_state(shell, 'casting', protocol='airplay', purpose='')
    shell.see('Manual: AirPlay')
    assert '"choice":"airplay"' in shell.connection('cast-1')
    assert monitors(shell) == 2


def test_film(shell):
    shell.click('Manual: AirPlay')
    shell.click('Film')
    wait_state(shell, 'casting', purpose='film')
    shell.see('Click to change')
    shell.see('Film')
    shell.wait(lambda: '"choice":"film"' in shell.connection('cast-1'), 'the choice to stay')


def test_work_again(shell):
    shell.click('Film')
    shell.click('Work')
    wait_state(shell, 'casting', protocol='web', purpose='work')
    shell.see('Click to change')
    shell.click('Stop Casting')
    wait_state(shell, 'stopped', reason='user')
    shell.wait(lambda: monitors(shell) == 1, 'the extra desktop to go')


def test_log(shell):
    complaints = shell.complaints()
    assert not complaints, '\n'.join(complaints)


try:
    driver.main(globals())
finally:
    tv.switch_off()
