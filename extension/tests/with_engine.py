# SPDX-License-Identifier: GPL-3.0-only
"""The menu with the real engine and pretend TVs. Needs a built engine:

    tools/build.sh
    PIPEWIRE=1 ENGINE=target/release/screenlob tests/hidden-shell.sh FOLDER python3 tests/with_engine.py

The hidden Shell has a network of its own, so no real TV is ever found.
"""
import time

import driver
import real
from real import state, wait_for_tv, wait_state

tv = real.pretend_tv()


def scales(shell):
    return shell.js('Main.layoutManager.monitors.map((_m, i) => global.display.get_monitor_scale(i))')


def monitors(shell):
    return shell.js('Main.layoutManager.monitors.length')


def test_start(shell):
    real.start_engine(shell)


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


def test_scale(shell):
    """GNOME gives the extra desktop what was chosen in the preferences."""
    shell.setting('scale', '1.25')
    shell.click('Pretend TV')
    wait_state(shell, 'casting', protocol='web', purpose='work')
    shell.wait(lambda: 1.25 in scales(shell), f'the scale: {scales(shell)}')
    shell.click('Copy of the screen')
    wait_state(shell, 'casting', mode='mirror')
    shell.setting('scale', '2')
    shell.click('Extra desktop')
    shell.wait(lambda: 2 in scales(shell), 'the other scale')
    shell.setting('scale', '0')
    shell.click('Stop Casting')
    wait_state(shell, 'stopped', reason='user')
    shell.see('Choose a TV')
    wait_for_tv(shell)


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
    # Over the web only the delay changes, and the picture stays.
    shell.js('''T.states = []; T.ext._caster.connect('changed',
        () => T.states.push(T.ext._caster.state.state)); true''')
    shell.click('Film')
    shell.click('Work')
    wait_state(shell, 'casting', protocol='web', purpose='work')
    shell.see('Click to change')
    assert set(shell.js('T.states')) == {'casting'}, shell.js('T.states')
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
