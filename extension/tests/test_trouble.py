# SPDX-License-Identifier: GPL-3.0-only
"""PIN, lost connections, and every way a cast can end."""
import json
import time

import driver

LIVING = {'device': 'living', 'mode': 'desktop', 'sound': 'tv', 'protocol': 'web'}

ENDINGS = {
    'tv_unreachable': 'Could not connect to Living Room TV. '
                      'Your windows are on the computer screen.',
    'wrong_pin': 'Living Room TV did not accept the PIN.',
    'refused': 'Living Room TV refused the connection.',
    'not_supported': 'Living Room TV seems to ask for a protection that Screenlob does not support. '
                     'Try another connection.',
    'no_encoder': 'This computer cannot prepare the picture for Living Room TV.',
    'capture_denied': 'GNOME did not allow the screen to be captured.',
    'window_closed': 'The window you were showing has been closed.',
    'ended_on_tv': 'Casting was ended on Living Room TV.',
    'failed': 'The picture could not be sent to Living Room TV.',
    'something_new': 'Something went wrong while casting to Living Room TV.',
}


def test_pin(shell):
    shell.start_engine()
    shell.open_menu()
    shell.click('Office TV (PIN 1234)')
    shell.click('Extra desktop')
    shell.see('Enter the PIN')
    shell.js('T.type("99x99")')
    shell.see('That is not the right PIN')
    assert shell.calls('SubmitPin') == [['9999']]
    shell.js('T.type("1234")')
    shell.see('Stop Casting')
    assert shell.calls('SubmitPin')[-1] == ['1234']
    shell.click('Stop Casting')


def boxes(shell):
    return shell.js('T.ext._tile.castMenu._view._digits._boxes.map(b => b.text).join("")')


def leave_and_return(shell):
    """A click next to the menu, and back through the bar."""
    shell.js('T.wiggle(1)')
    time.sleep(0.1)
    shell.js('T.press()')
    shell.wait(lambda: not shell.js('T.ext._tile.menu.isOpen'), 'the menu to close')
    shell.js('T.qs.menu.close()')
    time.sleep(0.5)
    shell.js('T.qs.menu.open()')
    time.sleep(0.5)
    shell.js('T.ext._tile.emit("clicked", 1)')
    shell.see('Enter the PIN')
    time.sleep(0.5)


def test_pin_after_a_click_outside(shell):
    shell.gsettings('set', 'org.gnome.desktop.interface', 'enable-animations', 'true')
    shell.click('Office TV (PIN 1234)')
    shell.see('Enter the PIN')
    for _ in range(2):
        shell.js('T.type("12")')
        shell.wait(lambda: boxes(shell) == '12', 'two digits')
        leave_and_return(shell)
        assert boxes(shell) == '', 'old digits'
    shell.js('T.type("1234")')
    shell.see('Stop Casting')
    assert shell.calls('SubmitPin')[-1] == ['1234']
    shell.click('Stop Casting')
    shell.see('Choose a TV')
    shell.gsettings('set', 'org.gnome.desktop.interface', 'enable-animations', 'false')


def test_pin_never_stuck_in_sending(shell):
    shell.click('Office TV (PIN 1234)')
    shell.see('Enter the PIN')
    shell.fake('FailNextCall')
    shell.js('T.type("1234")')
    shell.wait(lambda: boxes(shell) == '', 'empty boxes after an error')
    shell.js('T.type("1234")')
    shell.see('Stop Casting')
    shell.click('Stop Casting')


def test_pin_cancelled(shell):
    shell.click('Office TV (PIN 1234)')
    shell.see('Enter the PIN')
    shell.click('Cancel')
    shell.see('Choose a TV')
    assert shell.js('T.notifications()') == []


def test_reconnecting(shell):
    shell.set_state('reconnecting', deadline=int(time.time()) + 20, **LIVING)
    shell.see('Connection lost')
    shell.see('Your windows are safe')
    first = [t for t in shell.menu() if 'seconds left' in t]
    time.sleep(2.2)
    second = [t for t in shell.menu() if 'seconds left' in t]
    assert first and second and first != second, 'the countdown stands still'
    assert shell.js('T.indicator()') == ['screenlob-connecting-symbolic.svg', 'Reconnecting…']


def test_try_now_repeats_the_same(shell):
    # The last real cast was the Office TV; "Try Now" sends the same Start.
    before = shell.calls('Start')
    shell.click('Try Now')
    shell.see('Enter the PIN')
    after = shell.calls('Start')
    assert len(after) == len(before) + 1 and after[-1] == before[-1]
    shell.click('Cancel')


def test_stop_while_reconnecting(shell):
    shell.set_state('reconnecting', deadline=int(time.time()) + 20, **LIVING)
    shell.click('Stop')
    shell.see('Choose a TV')
    assert shell.js('T.notifications()') == []


def test_endings(shell):
    for reason, text in ENDINGS.items():
        shell.set_state('casting', **LIVING)
        shell.set_state('stopped', reason=reason, detail='only for the log', **LIVING)
        assert shell.js('T.notifications()') == [text], reason
        shell.see(text)
        assert not any('only for the log' in line for line in shell.menu())
        # Saying it twice must not make a second notification.
        shell.set_state('stopped', reason=reason, **LIVING)
        assert shell.js('T.notifications()') == [text], reason


def test_connect_again(shell):
    before = len(shell.calls('Start'))
    shell.js('T.press_action("Connect Again")')
    shell.see('Enter the PIN')
    assert len(shell.calls('Start')) == before + 1
    shell.click('Cancel')


def test_switched_off_tv(shell):
    shell.click('Garage TV (switched off)')
    shell.click('Copy of the screen')
    shell.see('Could not connect to Garage TV (switched off).')
    assert len(shell.js('T.notifications()')) == 1


def details(shell):
    shell.click('Copy TV Details')
    shell.see('Copied')
    return dict(line.split(': ', 1) for line in shell.clipboard().splitlines())


def test_details_of_a_failed_cast(shell):
    version = json.loads((driver.ROOT / 'src/metadata.json').read_text())['version-name']
    found = details(shell)
    assert list(found) == ['Screenlob', 'TV', 'TV software', 'Connection', 'System',
                           'GNOME', 'Graphics'], found
    assert found['Screenlob'] == f'{version} (engine unknown)'
    assert found['TV'] == found['TV software'] == 'unknown', 'this one does not tell'
    assert found['Connection'] == 'none'
    assert found['GNOME'][0].isdigit() and found['System'] != 'unknown', found
    assert 'Garage' not in shell.clipboard()
    shell.close_menu()
    shell.open_menu()
    assert 'Copy TV Details' not in shell.menu()


def test_details_of_a_good_cast(shell):
    folder = driver.DIR / '.local/lib/screenlob'
    folder.mkdir(parents=True)
    (folder / 'ENGINE-VERSION').write_text('0.1.0 (abc1234)\n')
    shell.click('Living Room TV')
    shell.click('Extra desktop')
    shell.casting()
    shell.set_state('stopped', reason='failed', **LIVING)
    found = details(shell)
    assert found['Screenlob'].endswith(' (engine abc1234)')
    assert (found['TV'], found['TV software']) == ('Example QE55', '1.2.3')
    assert found['Connection'] == 'Automatic (Work), used TV web browser'
    assert 'Living' not in shell.clipboard()
    shell.setting('remembered-tvs', '{}')


def test_refused_start(shell):
    shell.fake('FailNextCall')
    shell.click('Living Room TV')
    shell.click('Extra desktop')
    shell.see('Casting could not start')
    shell.close_menu()
    shell.open_menu()
    assert 'Casting could not start. Try again.' not in shell.menu()


def test_window_gone_cannot_repeat(shell):
    window = driver.window('Holiday photos')
    shell.wait(lambda: shell.js('global.get_window_actors().length') > 0, 'the window')
    shell.setting('remembered-tvs', '{}')
    shell.click('Living Room TV')
    shell.click('One window')
    shell.click('Holiday photos')
    shell.see('Stop Casting')
    window.kill()
    window.wait()
    time.sleep(0.5)
    shell.set_state('stopped', reason='window_closed', device='living', mode='window')
    assert shell.js('T.notifications()') == [ENDINGS['window_closed']]
    assert shell.js('T.press_action("Connect Again")') is False


def test_unreadable_engine(shell):
    # Anything the contract does not have must not break the menu.
    shell.set_state('dancing', device='nobody')
    shell.see('Choose a TV')
    shell.set_state('casting', device='gone', mode='hologram')
    shell.see('Stop Casting')
    shell.click('Stop Casting')


def test_log(shell):
    complaints = shell.complaints('Start failed: ', 'SubmitPin failed: ', 'only for the log', 'fake: ')
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
