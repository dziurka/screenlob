# SPDX-License-Identifier: GPL-3.0-or-later
"""The extension comes and goes, and so does the engine."""
import driver

CASTING = {'device': 'living', 'mode': 'desktop', 'sound': 'tv', 'protocol': 'web'}


def test_missing(shell):
    assert shell.js('T.tile()') == ['screenlob-off-symbolic.svg', 'Off', False]
    shell.open_menu()
    shell.see('No casting engine')
    shell.click('Try Again')
    shell.see('No casting engine')


def test_appears_while_open(shell):
    shell.start_engine()
    shell.see('Garage TV')


def test_many_tvs_and_none(shell):
    shell.fake('SetDevices', driver.GLib.Variant('(i)', (0,)))
    shell.wait(lambda: 'Living Room TV' not in shell.menu(), 'an empty list')
    shell.fake('SetDevices', driver.GLib.Variant('(i)', (5,)))
    shell.see('Garage TV')


def test_idle_engine_may_leave(shell):
    shell.close_menu()
    shell.stop_engine()
    assert shell.js('T.notifications()') == []


def test_crash_while_casting(shell):
    shell.start_engine()
    shell.set_state('casting', **CASTING)
    assert shell.js('T.indicator()')
    shell.stop_engine()
    assert shell.js('T.indicator()') is None
    told = shell.js('T.notifications()')
    assert told == ['The casting engine has stopped working.'], told
    shell.open_menu()
    shell.close_menu()


def test_disable_and_enable(shell):
    shell.start_engine()
    shell.set_state('casting', **CASTING)
    items = 'T.qs.menu._grid.get_n_children()'
    before = shell.js(items)
    for _ in range(3):
        shell.extension('disable')
        assert shell.js(items) < before, 'the tile is still there'
        assert not shell.calls('Stop'), 'the cast has to go on'
        shell.extension('enable')
        assert shell.js(items) == before
        shell.wait(lambda: shell.js('T.indicator()') ==
                   ['screenlob-desktop-symbolic.svg', 'living'], 'the running cast')


def test_disable_with_open_menu(shell):
    for state, extra in (('casting', {}), ('needs_pin', {}),
                         ('reconnecting', {'deadline': 1}), ('idle', {})):
        shell.set_state(state, **{**CASTING, **extra})
        shell.open_menu()
        shell.extension('disable')
        shell.extension('enable')
    shell.open_menu()
    shell.extension('disable')
    assert len(shell.calls('StopDiscovery')) == len(shell.calls('StartDiscovery'))
    shell.extension('enable')
    # Off and on again, faster than the engine can answer.
    shell.js('for (let i = 0; i < 5; i++) { T.ext.disable(); T.ext.enable(); }')
    shell.open_menu()
    shell.see('Garage TV')


def test_log(shell):
    complaints = shell.complaints('StartDiscovery failed: ')
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
