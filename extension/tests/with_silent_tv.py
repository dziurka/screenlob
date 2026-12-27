# SPDX-License-Identifier: GPL-3.0-only
"""The menu with the real engine and a TV that says nothing when it should open our app.

Started like with_engine.py.
"""
import time

import driver
import real
from real import state, wait_for_tv, wait_state

tv = real.pretend_tv(lacks_app='5FB39F59', says_nothing=True)


def waits(shell, seconds):
    """The loader has to be there all the time."""
    shell.wait(lambda: 'asked for' in tv.log.read_text(), 'the question for our app')
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        assert state(shell)['state'] == 'connecting', state(shell)
        assert shell.js('T.turning()') and shell.js('T.ext._tile.menu.isOpen')
        assert shell.js('T.tile()')[1] == 'Connecting…'
        time.sleep(0.2)


def test_start(shell):
    real.start_engine(shell)
    shell.gsettings('set', 'org.gnome.desktop.interface', 'enable-animations', 'true')
    shell.setting('remembered-tvs', "{'cast-1': ('Pretend TV', 'desktop')}")
    shell.open_menu()
    tv.switch_on()
    shell.see('Pretend TV', 10)


def test_can_be_stopped(shell):
    shell.click('Pretend TV')
    waits(shell, 4)
    shell.screenshot('waiting')
    begin = time.monotonic()
    shell.click('Cancel')
    wait_state(shell, 'stopped', 5, reason='user')
    print('stopped after', round(time.monotonic() - begin, 1), flush=True)
    shell.see('Choose a TV')
    assert shell.js('T.notifications()') == []
    wait_for_tv(shell)


def test_goes_on(shell):
    begin = time.monotonic()
    shell.click('Pretend TV')
    waits(shell, 7)
    shell.see('Enter the PIN', 15)
    print('went on after', round(time.monotonic() - begin, 1), flush=True)
    shell.click('Cancel')
    wait_state(shell, 'stopped')


def test_log(shell):
    complaints = shell.complaints()
    assert not complaints, '\n'.join(complaints)


try:
    driver.main(globals())
finally:
    tv.switch_off()
