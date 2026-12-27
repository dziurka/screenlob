# SPDX-License-Identifier: GPL-3.0-only
"""Choosing a TV and a mode, the controls while casting, and what is remembered."""
import time

import driver


def test_search_only_while_open(shell):
    shell.start_engine()
    assert not shell.calls('StartDiscovery')
    # The tile alone is enough: it has to know which TVs are there.
    shell.js('T.qs.menu.open()')
    shell.wait(lambda: shell.calls('StartDiscovery'), 'the search')
    shell.open_menu()
    shell.see('Garage TV')
    shell.js('T.ext._tile.menu.close()')
    assert len(shell.calls('StartDiscovery')) == 1
    assert not shell.calls('StopDiscovery')
    shell.close_menu()
    assert len(shell.calls('StopDiscovery')) == 1


def test_first_click_asks(shell):
    shell.open_menu()
    shell.click('Living Room TV')
    shell.see('What to show?')
    shell.click('Back')
    shell.see('Choose a TV')
    shell.click('Living Room TV')
    shell.click('Extra desktop')
    shell.see('the TV…')
    assert shell.js('T.indicator()') == ['screenlob-connecting-symbolic.svg', 'Connecting…']
    shell.see('Stop Casting')
    device, _ = shell.calls('Start')[-1]
    assert device == 'living'
    assert shell.start_options() == {
        'mode': 'desktop', 'position': 'above', 'sound': 'tv',
        'purpose': 'work'}, shell.start_options()
    assert shell.js('T.indicator()') == ['screenlob-desktop-symbolic.svg', 'Living Room TV']
    assert shell.js('T.tile()') == ['screenlob-desktop-symbolic.svg', 'Living Room TV', True]
    assert 'Notifications: muted' not in shell.menu()


def set_scale(shell, value):
    shell.setting('scale', str(value))
    shell.wait(lambda: shell.js("T.ext._caster._settings.get_double('scale')") == value,
               'the Shell to notice')


def test_scale(shell):
    """Only when chosen, and only for the extra desktop."""
    shell.stop_casting()
    set_scale(shell, 1.25)
    shell.click('Living Room TV')
    shell.see('Stop Casting')
    assert shell.start_options()['scale'] == 1.25, shell.start_options()
    shell.click('Copy of the screen')
    shell.see('Notifications: muted')
    assert 'scale' not in shell.calls('SetMode')[-1][0]
    shell.click('Extra desktop')
    shell.wait(lambda: shell.calls('SetMode')[-1][0].get('scale') == 1.25, 'the scale')
    set_scale(shell, 0)
    shell.stop_casting()
    shell.click('Living Room TV')
    shell.see('Stop Casting')
    assert 'scale' not in shell.start_options()


def test_change_mode(shell):
    shell.click('Copy of the screen')
    shell.see('Notifications: muted')
    assert shell.calls('SetMode')[-1][0]['mode'] == 'mirror'
    assert shell.calls('SetMode')[-1][0]['connector']
    assert shell.js('T.indicator()')[0] == 'screenlob-mirror-symbolic.svg'


def test_quality(shell):
    assert ' fps' not in ' '.join(shell.menu()), 'off until somebody wants it'
    shell.setting('show-quality', 'true')
    shell.set_quality()
    shell.see('Measuring the picture')
    shell.set_quality(fps=58, delay=45)
    shell.see('58 fps · about 45 ms delay')
    shell.set_quality(fps=1)
    shell.wait(lambda: '1 fps' in shell.menu(), 'one frame')
    assert ' delay' not in ' '.join(shell.menu())
    shell.close_menu()
    shell.set_quality(fps=30)       # nobody looks
    shell.open_menu()
    shell.see('30 fps')
    shell.setting('show-quality', 'false')
    shell.set_quality(fps=31)
    shell.wait(lambda: ' fps' not in ' '.join(shell.menu()), 'the line to go')


def test_window(shell):
    window = driver.window('Holiday photos')
    shell.wait(lambda: shell.js('global.get_window_actors().length') > 0, 'the window')
    shell.click('One window')
    shell.see('Holiday photos')
    shell.click('Back')
    shell.see('Stop Casting')
    shell.click('One window')
    shell.click('Holiday photos')
    shell.see('Stop Casting')
    sent = shell.calls('SetMode')[-1][0]
    wanted = shell.js('global.get_window_actors()[0].meta_window.get_id()')
    assert sent == {'mode': 'window', 'window': wanted}, sent
    assert shell.js('T.indicator()')[0] == 'screenlob-window-symbolic.svg'
    window.kill()
    window.wait()


def test_sound(shell):
    shell.click('Sound: TV')
    shell.see('Sound: computer')
    shell.click('Sound: computer')
    shell.see('Sound: TV')
    assert shell.calls('SetSound') == [['computer'], ['tv']]


def test_sound_refused_by_the_tv(shell):
    shell.set_state('casting', device='living', mode='mirror', sound='computer', protocol='web')
    shell.see('Sound: computer')
    shell.see('The TV refused.')
    shell.click('Sound: computer')
    assert shell.calls('SetSound')[-1] == ['tv']
    shell.see('Sound: TV')


def test_refused_change(shell):
    shell.fake('FailNextCall')
    shell.click('Extra desktop')
    shell.see('That did not work')
    shell.click('Extra desktop')
    shell.wait(lambda: 'That did not work. Try again.' not in shell.menu(), 'the text to go')


def test_stop(shell):
    shell.click('Stop Casting')
    shell.see('Choose a TV')
    assert shell.js('T.indicator()') is None
    assert shell.js('T.notifications()') == []


def test_one_click_on_the_tile(shell):
    # "Remember my choice" was ticked, so the tile knows what to do.
    shell.close_menu()
    assert shell.js('T.tile()') == ['screenlob-off-symbolic.svg', 'Living Room TV', False]
    before = len(shell.calls('Start'))
    shell.js('T.qs.menu.open()')
    shell.click('Cast')
    shell.see('Stop Casting')
    assert len(shell.calls('Start')) == before + 1
    shell.click('Stop Casting')


def test_unticked_is_not_remembered(shell):
    shell.click('Bedroom TV (no sound)')
    shell.click('Remember my choice')
    shell.click('Copy of the screen')
    shell.see('Stop Casting')
    assert 'silent' not in shell.setting('remembered-tvs')
    assert 'living' in shell.setting('remembered-tvs')


def test_no_sound(shell):
    shell.see('Sound: computer')
    shell.see('Not available with this connection')
    shell.click('Sound: computer')
    assert len(shell.calls('SetSound')) == 3, 'the row must not react'
    shell.click('Stop Casting')


def test_window_remembered_still_asks_which(shell):
    shell.setting('remembered-tvs', "{'living': ('Living Room TV', 'window')}")
    shell.click('Living Room TV')
    shell.see('Which window?')
    shell.see('No windows are open')
    shell.click('Back')
    shell.see('Choose a TV')


def test_keyboard(shell):
    shell.setting('remembered-tvs', '{}')
    shell.click('Living Room TV')
    for key in ('Down', 'Return'):
        shell.js(f'T.press_key("{key}")')
        time.sleep(0.2)
    shell.see('Stop Casting')
    shell.click('Stop Casting')


def test_log(shell):
    complaints = shell.complaints('SetMode failed: ')
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
