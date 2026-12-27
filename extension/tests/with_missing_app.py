# SPDX-License-Identifier: GPL-3.0-only
"""The menu with the real engine and a TV that cannot open our app, but DashCast.

Started like with_engine.py.
"""
from pathlib import Path

import driver
import real
from real import wait_state
from tvs import CAST

OURS, DASHCAST = '5FB39F59', '84912283'
tv = real.pretend_tv(lacks_app=OURS)


def asked_for():
    return [line.split()[2] for line in tv.log.read_text().splitlines()
            if line.startswith('asked for')]


def stop(shell):
    shell.click('Stop Casting')
    wait_state(shell, 'stopped', reason='user')
    shell.see('Choose a TV')
    # It serves one visitor and starts again.
    shell.wait(lambda: f':{CAST:04X} 00000000:0000 0A' in Path('/proc/net/tcp').read_text(), 'the TV')


def test_start(shell):
    real.start_engine(shell)
    shell.setting('remembered-tvs', "{'cast-1': ('Pretend TV', 'desktop')}")
    shell.open_menu()
    tv.switch_on()
    shell.see('Pretend TV', 10)


def test_automatic_goes_on(shell):
    shell.click('Pretend TV')
    shell.see('Enter the PIN', 20)
    shell.js('T.type("1234")')
    wait_state(shell, 'casting', protocol='airplay', purpose='work')
    assert asked_for()[0] == OURS, asked_for()
    shell.see('Click to change')
    shell.screenshot('1-automatic')
    assert not shell.js('T.cut()')


def test_by_hand(shell):
    before = len(asked_for())
    shell.pick('Work', 'AirPlay')
    wait_state(shell, 'casting', protocol='airplay', purpose='')
    shell.pick('Manual: AirPlay', 'TV web browser')
    shell.see('TV web browser did not work. Still using AirPlay.')
    wait_state(shell, 'casting', protocol='airplay')
    assert OURS in asked_for()[before:]
    shell.screenshot('2-by-hand')
    assert not shell.js('T.cut()')
    stop(shell)


def test_dashcast(shell):
    before = len(asked_for())
    shell.setting('use-dashcast', 'true')
    shell.setting('tv-connections', '{}')
    shell.click('Pretend TV')
    wait_state(shell, 'casting', protocol='web', purpose='work')
    assert set(asked_for()[before:]) == {DASHCAST}, asked_for()
    assert tv.log.read_text().count('page:') == 1
    stop(shell)


def test_and_back(shell):
    before = len(asked_for())
    shell.setting('use-dashcast', 'false')
    shell.click('Pretend TV')
    wait_state(shell, 'casting', protocol='airplay', purpose='work')
    assert asked_for()[before] == OURS and DASHCAST not in asked_for()[before:], asked_for()
    stop(shell)


def test_log(shell):
    complaints = shell.complaints()
    assert not complaints, '\n'.join(complaints)


try:
    driver.main(globals())
finally:
    tv.switch_off()
