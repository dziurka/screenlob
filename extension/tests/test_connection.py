# SPDX-License-Identifier: GPL-3.0-only
"""What is said while connecting, and another protocol during a cast."""
import time

import driver

LIVING = {'device': 'living', 'mode': 'desktop', 'sound': 'tv', 'protocol': 'web'}


def animations(shell, value):
    shell.gsettings('set', 'org.gnome.desktop.interface', 'enable-animations', value)
    time.sleep(0.5)


def test_loader_in_the_list(shell):
    shell.start_engine()
    shell.hide_tvs('living', 'silent', 'pin', 'flaky', 'dead')
    animations(shell, 'true')
    shell.open_menu()
    shell.see('Looking for TVs…')
    shell.wait(lambda: shell.js('T.turning()'), 'the spinner')
    shell.hide_tvs()
    shell.js('T.ext._caster.engine.startDiscovery()')
    shell.see('Garage TV')
    assert shell.js('T.turning()') is None


def test_steps(shell):
    for step, text in (('finding', 'Looking for the TV…'),
                       ('opening', 'Opening the picture on the TV…'),
                       ('waiting_for_picture', 'Waiting for the picture…'),
                       ('something_new', 'Connecting…')):
        shell.set_state('connecting', step=step, **LIVING)
        shell.see(text)
        assert shell.js('T.turning()')
    shell.set_state('connecting', **LIVING)
    shell.see('Connecting…')
    shell.set_state('reconnecting', deadline=int(time.time()) + 20, **LIVING)
    shell.see('Connecting again…')
    assert shell.js('T.turning()')


def test_still_when_nobody_looks(shell):
    spinner = 'T.ext._tile.castMenu._view._loader._spinner._playing'
    assert shell.js(spinner)
    shell.close_menu()
    shell.wait(lambda: not shell.js(spinner), 'the spinner to stop')
    shell.open_menu()
    shell.wait(lambda: shell.js(spinner), 'the spinner to go on')


def test_less_motion(shell):
    motion = ('set', 'org.gnome.desktop.a11y.interface', 'reduced-motion')
    shell.gsettings(*motion, 'reduce')
    shell.wait(lambda: shell.js('T.turning()') is False, 'the spinner to stop')
    shell.gsettings(*motion, 'no-preference')
    shell.wait(lambda: shell.js('T.turning()'), 'the spinner to go on')
    animations(shell, 'false')
    assert shell.js('T.turning()') is False
    shell.see('Connecting again…')
    shell.click('Stop')
    shell.see('Cast to a TV')


def test_change(shell):
    shell.click('Living Room TV')
    shell.click('Extra desktop')
    shell.see('Connection: Automatic (TV web browser)')
    shell.click('Connection: Automatic (TV web browser)')
    shell.see('How to connect?')
    for text in ('Automatic', 'TV web browser', 'AirPlay', 'Google Cast', 'Smallest delay'):
        shell.see(text)
    shell.click('Back')
    shell.see('Stop Casting')
    shell.click('Connection: Automatic (TV web browser)')
    shell.click('Google Cast')
    shell.see('Waiting for the picture…')
    shell.see('Connection: Google Cast')
    assert shell.calls('SetProtocol') == [['cast']]
    assert "'protocol': <'cast'>" in shell.setting('last-cast')
    assert shell.setting('protocol') == "''", 'the preference is for all casts'


def test_same_again_does_nothing(shell):
    shell.click('Connection: Google Cast')
    shell.click('Google Cast')
    shell.see('Stop Casting')
    assert len(shell.calls('SetProtocol')) == 1


def test_failed(shell):
    shell.click('Connection: Google Cast')
    shell.click('AirPlay')
    shell.see('AirPlay did not work, back to Google Cast')
    shell.see('Living Room TV refused the connection.')
    shell.see('Connection: Google Cast')
    assert "'protocol': <'cast'>" in shell.setting('last-cast')


def test_refused(shell):
    shell.click('Connection: Google Cast')
    shell.fake('FailNextCall')
    shell.click('Automatic')
    shell.see('That did not work')
    assert "'protocol': <'cast'>" in shell.setting('last-cast')


def test_back_to_automatic(shell):
    shell.click('Connection: Google Cast')
    shell.click('Automatic')
    shell.see('Connection: Automatic (TV web browser)')
    assert shell.calls('SetProtocol')[-1] == ['']
    assert 'protocol' not in shell.setting('last-cast')


def test_kept_when_the_mode_changes(shell):
    shell.click('Connection: Automatic (TV web browser)')
    shell.click('Google Cast')
    shell.see('Connection: Google Cast')
    shell.click('Copy of the screen')
    shell.see('Notifications: muted')
    assert "'protocol': <'cast'>" in shell.setting('last-cast')


def test_failed_choice_can_be_tried_again(shell):
    before = len(shell.calls('SetProtocol'))
    for _ in range(2):
        shell.click('Connection: Google Cast')
        shell.click('AirPlay')
        shell.see('AirPlay did not work, back to Google Cast')
    assert len(shell.calls('SetProtocol')) == before + 2
    shell.click('Sound: TV')
    shell.wait(lambda: 'did not work' not in ' '.join(shell.menu()), 'the text to go')


def test_choice_goes_away_with_the_cast(shell):
    shell.click('Connection: Google Cast')
    shell.see('How to connect?')
    shell.set_state('stopped', reason='user')
    shell.see('Cast to a TV')


def test_only_what_the_tv_has(shell):
    shell.click('Kitchen TV (loses signal)')
    shell.click('Extra desktop')
    shell.click('Connection: Automatic (TV web browser)')
    shell.see('How to connect?')
    assert 'AirPlay' not in shell.menu() and 'Google Cast' not in shell.menu()
    shell.click('Back')
    shell.click('Stop Casting')


def test_pin_in_the_middle(shell):
    shell.click('Office TV (PIN 1234)')
    shell.click('Extra desktop')
    shell.see('Enter the PIN')
    shell.js('T.type("1234")')
    shell.click('Connection: Automatic (AirPlay)')
    shell.click('TV web browser')
    shell.see('Connection: TV web browser')
    stops = len(shell.calls('Stop'))
    for leave, sent in ((lambda: shell.click('Cancel'), ''),
                        (lambda: shell.js('T.type("9999")'), '9999')):
        shell.click('Connection: TV web browser')
        shell.click('AirPlay')
        shell.see('Enter the PIN')
        leave()
        shell.see('AirPlay did not work, back to TV web browser')
        assert shell.calls('SubmitPin')[-1] == [sent]
    assert len(shell.calls('Stop')) == stops, 'the cast has to go on'
    assert "'protocol': <'web'>" in shell.setting('last-cast')
    shell.click('Stop Casting')


def test_app_on_the_tv(shell):
    """The one from the preferences goes with every start, and is named right."""
    texts = {
        '0123ABCD': 'could not open the Screenlob app. Try another connection, or check the app ID',
        'dashcast': 'could not open DashCast.',
        None: 'could not open the app that shows the picture.',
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
    shell.click('Stop Casting')


def test_old_engine(shell):
    shell.close_menu()
    shell.stop_engine()
    shell.start_engine('--old')
    shell.open_menu()
    shell.click('Living Room TV')
    shell.see('Connecting…')
    shell.see('Stop Casting')
    assert not any('Connection:' in text for text in shell.menu())
    shell.click('Stop Casting')


def test_log(shell):
    complaints = shell.complaints('SetProtocol failed: ')
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
