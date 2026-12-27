# SPDX-License-Identifier: GPL-3.0-or-later
"""The tile promises one click only for a TV that is there."""
import time

import driver

OFF = ['screenlob-off-symbolic.svg', 'Off', False]
READY = ['screenlob-off-symbolic.svg', 'Living Room TV', False]


def remember(shell):
    shell.setting('remembered-tvs', "{'living': ('Living Room TV', 'desktop')}")
    shell.setting('last-cast', "{'id': <'living'>, 'name': <'Living Room TV'>, "
                  "'options': <{'mode': <'desktop'>, 'position': <'above'>, 'sound': <'tv'>}>}")
    time.sleep(1.5)     # the running Shell has to notice


def test_no_engine(shell):
    remember(shell)
    shell.js('T.qs.menu.open()')
    time.sleep(0.4)
    assert shell.js('T.tile()') == OFF
    shell.close_menu()


def test_missing_tv(shell):
    shell.start_engine()
    shell.hide_tvs('living')
    shell.js('T.qs.menu.open()')
    time.sleep(1.2)
    assert shell.js('T.tile()') == OFF
    shell.click('Cast')
    shell.see('Garage TV')
    assert not shell.calls('Start')


def test_found_later_does_not_start(shell):
    shell.hide_tvs()
    shell.js('T.ext._caster.engine.startDiscovery()')
    shell.see('Living Room TV')
    time.sleep(1.5)
    assert not shell.calls('Start'), 'nobody clicked on it'
    assert shell.js('T.tile()') == READY


def test_one_click_when_there(shell):
    shell.close_menu()
    shell.js('T.qs.menu.open()')
    shell.click('Cast')
    shell.see('Stop Casting')
    assert len(shell.calls('Start')) == 1


def test_name_stays_while_casting(shell):
    shell.hide_tvs('living')
    assert shell.js('T.tile()')[1:] == ['Living Room TV', True]
    shell.click('Stop Casting')
    shell.see('Cast to a TV')
    assert shell.js('T.tile()') == OFF


def test_gone_while_choosing(shell):
    shell.click('Garage TV (switched off)')
    shell.see('What to show?')
    shell.hide_tvs('dead')
    shell.click('Copy of the screen')
    shell.see('Garage TV (switched off) cannot be found.')
    assert len(shell.calls('Start')) == 1


def test_connect_again_to_a_missing_tv(shell):
    shell.hide_tvs('living')
    shell.set_state('casting', device='living', mode='desktop')
    shell.set_state('stopped', reason='tv_unreachable', device='living', mode='desktop')
    shell.close_menu()
    assert shell.js('T.press_action("Connect Again")')
    shell.wait(lambda: shell.js('T.qs.menu.isOpen'), 'Quick Settings')
    assert len(shell.calls('Start')) == 1
    shell.close_menu()


def test_try_now_only_when_there(shell):
    state = {'device': 'living', 'mode': 'desktop', 'deadline': int(time.time()) + 25}
    shell.set_state('reconnecting', **state)
    shell.open_menu()
    shell.click('Try Now')
    assert len(shell.calls('Start')) == 1
    shell.hide_tvs()
    shell.js('T.ext._caster.engine.startDiscovery()')
    time.sleep(1.5)
    shell.click('Try Now')
    assert len(shell.calls('Start')) == 2
    shell.see('Stop Casting')
    shell.click('Stop Casting')


def test_log(shell):
    complaints = shell.complaints('StartDiscovery failed: ')
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
