# SPDX-License-Identifier: GPL-3.0-or-later
"""Menu, installed engine and a pretend Cast TV, from the first click to the last."""
import time

import package
from package import chosen_output, driver, monitors, state, wait_state
from tvs import Tv

tv = Tv('Pretend TV')


def test_install(shell):
    package.install(shell)
    assert shell.js('T.tile()')[1] == 'Off'
    shell.wait(lambda: package.engine_runs(shell), 'the engine after login')
    assert package.property_of(shell, 'Devices') == [], 'nobody has asked for TVs'
    # The page needs a browser on the TV; that has a test of its own.
    shell.setting('protocol', 'cast')
    tv.switch_on()


def test_list(shell):
    shell.open_menu()
    shell.see('Pretend TV')
    shell.screenshot('1-list')
    shell.click('Pretend TV')
    shell.see('What to show?')
    shell.screenshot('2-choice')


def test_desktop(shell):
    assert monitors(shell) == 1
    shell.click('Extra desktop')
    wait_state(shell, 'casting', mode='desktop', protocol='cast', sound='tv')
    shell.see('Stop Casting')
    shell.wait(lambda: monitors(shell) == 2, 'the extra monitor')
    places = shell.js('Main.layoutManager.monitors.map(m => [m.x, m.y, m.index === '
                      'Main.layoutManager.primaryIndex])')
    ours = next(p for p in places if p[2])
    extra = next(p for p in places if not p[2])
    assert extra[1] < ours[1], f'not above: {places}'
    assert chosen_output() == 'screenlob-output'
    shell.screenshot('3-desktop')


def test_picture_arrives(shell):
    before = tv.frames()
    # Something has to move.
    for x in range(20):
        shell.js(f'T.wiggle({x})')
        time.sleep(0.1)
    shell.wait(lambda: tv.frames() > before, 'pictures')


def test_copy(shell):
    shell.click('Copy of the screen')
    wait_state(shell, 'casting', mode='mirror')
    shell.see('Notifications: muted')
    assert shell.banners() is False
    shell.wait(lambda: monitors(shell) == 1, 'the extra monitor to go')
    shell.screenshot('4-copy')


def test_sound(shell):
    shell.click('Sound: TV')
    wait_state(shell, 'casting', sound='computer')
    shell.see('Sound: computer')
    assert chosen_output() != 'screenlob-output'
    shell.click('Sound: computer')
    wait_state(shell, 'casting', sound='tv')
    assert chosen_output() == 'screenlob-output'


def test_window(shell):
    window = driver.window('Holiday photos')
    shell.wait(lambda: shell.js('global.get_window_actors().length') > 0, 'the window')
    shell.click('One window')
    shell.click('Holiday photos')
    wait_state(shell, 'casting', mode='window')
    assert shell.banners() is True
    shell.screenshot('5-window')
    window.kill()
    window.wait()
    wait_state(shell, 'stopped', reason='window_closed')
    told = shell.js('T.notifications()')
    assert told == ['The window you were showing has been closed.'], told
    shell.see('Cast to a TV')


def test_reconnect(shell):
    shell.click('Pretend TV')
    shell.click('Extra desktop')
    wait_state(shell, 'casting')
    shell.wait(lambda: monitors(shell) == 2, 'the extra monitor')
    tv.switch_off()
    wait_state(shell, 'reconnecting', 15)
    shell.see('Connection lost')
    shell.screenshot('6-reconnecting')
    assert monitors(shell) == 2, 'the windows have to stay where they are'
    tv.switch_on()
    wait_state(shell, 'casting', 15)
    shell.see('Stop Casting')


def test_stop(shell):
    shell.click('Stop Casting')
    wait_state(shell, 'stopped', reason='user')
    shell.see('Cast to a TV')
    shell.wait(lambda: monitors(shell) == 1, 'the extra monitor to go')
    shell.wait(lambda: chosen_output() != 'screenlob-output', 'the sound to come back')
    assert shell.banners() is True


def test_log(shell):
    complaints = shell.complaints('window_closed: ')
    assert not complaints, '\n'.join(complaints)


try:
    driver.main(globals())
finally:
    tv.switch_off()
