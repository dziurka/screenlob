# SPDX-License-Identifier: GPL-3.0-only
"""TVs with fewer connections, older versions, and the app on the TV."""
import time

import driver

LIVING = {'device': 'living', 'mode': 'desktop', 'sound': 'tv', 'protocol': 'web'}


def test_start(shell):
    shell.start_engine()
    shell.open_menu()
    shell.see('Experimental')       # the one that says it is an Apple TV
    assert shell.menu().count('Experimental') == 1
    shell.click('Living Room TV')
    shell.click('Extra desktop')
    shell.casting()
    shell.stop_casting()


def test_one_way(shell):
    shell.click('Kitchen TV (loses signal)')
    shell.click('Extra desktop')
    shell.see('Stop Casting')
    assert shell.start_options()['purpose'] == 'work'
    assert 'Work' not in shell.menu() and 'Click to change' not in shell.menu()
    shell.stop_casting()
    shell.see('Remembered: Extra desktop · Experimental')


def test_only_what_the_tv_has(shell):
    shell.click('Office TV (PIN 1234)')
    shell.click('Extra desktop')
    shell.see('Enter the PIN')
    shell.js('T.type("1234")')
    shell.see('Work')
    shell.click('Work')
    shell.click('Manual')
    shell.see('AirPlay')
    assert 'Google Cast' not in shell.menu()
    shell.click('TV web browser')
    shell.see('Manual: TV web browser')


def test_pin_in_the_middle(shell):
    stops = len(shell.calls('Stop'))
    for leave, sent in ((lambda: shell.click('Cancel'), ''),
                        (lambda: shell.js('T.type("9999")'), '9999')):
        shell.pick('Manual: TV web browser', 'AirPlay')
        shell.see('Enter the PIN')
        leave()
        shell.see('Manual: TV web browser')
        # Whoever has cancelled does not need to hear about it.
        shell.see('AirPlay did not work. Still using TV web browser. The PIN was wrong.' if sent else 'Click to change')
        assert shell.calls('SubmitPin')[-1] == [sent]
    assert len(shell.calls('Stop')) == stops, 'the cast has to go on'
    assert '"choice":"web"' in shell.connection('pin')
    shell.stop_casting()


def test_choice_from_an_old_version(shell):
    """0.3 had one protocol for all TVs."""
    shell.close_menu()
    shell.setting('tv-connections', '{}')
    shell.setting('protocol', 'cast')
    shell.extension('disable')
    shell.extension('enable')
    assert shell.setting('protocol') == "''"
    for tv in ('living', 'flaky', 'pin'):
        assert '"choice":"cast"' in shell.connection(tv), tv
    shell.open_menu()
    shell.click('Living Room TV')
    shell.see('Manual: Google Cast')
    shell.stop_casting()
    shell.click('Office TV (PIN 1234)')     # it has no Google Cast
    shell.see('Enter the PIN')
    assert shell.start_options()['purpose'] == 'work'
    shell.click('Cancel')
    shell.see('Choose a TV')


def test_app_on_the_tv(shell):
    """The one from the preferences goes with every start, and is named right."""
    texts = {
        '0123ABCD': 'could not open the Screenlob app. Try another connection, or check the app ID',
        'dashcast': 'could not open DashCast.',
        None: 'could not open the Screenlob app. Try another connection.',
    }
    shell.click('Living Room TV')
    shell.see('Stop Casting')
    assert 'receiver' not in shell.start_options()
    for receiver, text in texts.items():
        shell.setting('use-dashcast', str(receiver == 'dashcast').lower())
        shell.setting('cast-app-id', "'0123ABCD'" if receiver else "''")
        time.sleep(1.5)     # the running Shell has to notice
        shell.set_state('stopped', reason='receiver_unavailable', **LIVING)
        shell.js('T.press_action("Connect Again")')
        shell.see('Stop Casting')
        assert shell.start_options().get('receiver') == receiver
        shell.click('Copy of the screen')
        shell.set_state('stopped', reason='receiver_unavailable', **LIVING)
        shell.see(text)
        shell.js('T.press_action("Connect Again")')
        shell.see('Stop Casting')
        assert shell.start_options().get('receiver') == receiver, 'kept with the mode'
    shell.stop_casting()


def test_old_engine(shell):
    shell.close_menu()
    shell.stop_engine()
    shell.start_engine('--old')
    shell.open_menu()
    shell.click('Living Room TV')
    shell.see('Connecting…')
    shell.see('Stop Casting')
    assert 'Click to change' not in shell.menu() and 'purpose' not in shell.start_options()
    shell.stop_casting()


def test_log(shell):
    complaints = shell.complaints('SetProtocol failed: ', 'SetPurpose failed: ')
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
