# SPDX-License-Identifier: GPL-3.0-only
"""Work, film, or a connection chosen by hand, during a cast."""
import driver

LIVING = {'device': 'living', 'mode': 'desktop', 'sound': 'tv', 'protocol': 'web'}


def test_start(shell):
    shell.start_engine()
    shell.open_menu()


def test_work_at_first(shell):
    shell.click('Living Room TV')
    shell.click('Extra desktop')
    shell.see('Click to change')
    assert shell.start_options()['purpose'] == 'work'
    assert not {'protocol', 'prefer'} & set(shell.start_options())
    shell.click('Work')
    for text in ('What are you casting?', 'Fastest response to mouse and keyboard',
                 'Film', 'Smooth picture for watching', 'Manual', 'Choose the connection yourself'):
        shell.see(text)
    assert chosen(shell) == ['Work']
    shell.click('Back')
    shell.see('Stop Casting')


def chosen(shell):
    return shell.js("[...T.ext._tile.castMenu._view._rows.values(), "
                    "T.ext._tile.castMenu._view._manual]"
                    ".filter(r => r?.visible && r._icon.opacity).map(r => r._title.text)")


def note(shell):
    row = 'T.ext._tile.castMenu._view._connection'
    return shell.js(f'{row}._note.visible ? {row}._note.text : null')


def test_the_way_in_use(shell):
    assert note(shell) == '(TV web browser)'
    shell.set_state('casting', purpose='work', **{**LIVING, 'protocol': 'cast'})
    shell.wait(lambda: note(shell) == '(Google Cast)', 'the other way')
    shell.set_state('casting', purpose='', **LIVING)
    shell.see('Manual: TV web browser')
    assert note(shell) is None
    shell.set_state('casting', purpose='work', **LIVING)
    shell.wait(lambda: note(shell) == '(TV web browser)', 'the way after the purpose')


def test_same_again_does_nothing(shell):
    shell.click('Work')
    shell.click('Work')
    shell.see('Stop Casting')
    assert not shell.calls('SetPurpose')


def test_film(shell):
    # Over the web only the delay changes, and the picture stays.
    shell.js('''T.states = []; T.ext._caster.connect('changed',
        () => T.states.push(T.ext._caster.state.state)); true''')
    shell.click('Work')
    shell.click('Film')
    shell.see('Click to change')
    shell.see('Film')
    assert set(shell.js('T.states')) == {'casting'}, shell.js('T.states')
    assert shell.calls('SetPurpose') == [['film', '']]
    shell.wait(lambda: '"choice":"film"' in shell.connection('living'), 'the choice to stay')


def test_manual(shell):
    shell.click('Film')
    shell.click('Manual')
    for text in ('Connection', 'Same TV, another way to send the picture.',
                 'TV web browser', 'Fastest response', 'AirPlay', 'Smooth picture',
                 'Google Cast', 'Works with most TVs'):
        shell.see(text)
    assert chosen(shell) == ['TV web browser'], 'in use, although the engine has chosen it'
    assert not any('Automatic' in text for text in shell.menu())
    shell.click('Back')
    shell.see('What are you casting?')
    shell.click('Manual')
    shell.click('Google Cast')
    shell.see('Waiting for the picture…')
    shell.see('Manual: Google Cast')
    assert shell.calls('SetProtocol') == [['cast']]
    assert '"choice":"cast"' in shell.connection('living')
    shell.click('Manual: Google Cast')
    assert chosen(shell) == ['Manual']
    shell.click('Manual')
    assert chosen(shell) == ['Google Cast']
    shell.click('Google Cast')
    shell.see('Stop Casting')
    assert len(shell.calls('SetProtocol')) == 1


def test_failed(shell):
    for count in (2, 3):
        shell.pick('Manual: Google Cast', 'AirPlay')
        shell.see('AirPlay did not work. Still using Google Cast.')
        assert 'refused the connection' not in ' '.join(shell.menu())
        shell.see('Manual: Google Cast')
        assert len(shell.calls('SetProtocol')) == count
    assert '"choice":"cast"' in shell.connection('living')
    shell.click('Sound: TV')
    shell.wait(lambda: 'did not work' not in ' '.join(shell.menu()), 'the text to go')


def test_refused(shell):
    shell.click('Manual: Google Cast')
    shell.fake('FailNextCall')
    shell.click('Work')
    shell.see('That did not work')
    assert '"choice":"cast"' in shell.connection('living')


def test_kept_for_the_next_cast(shell):
    shell.click('Copy of the screen')
    shell.see('Notifications: muted')
    shell.stop_casting()
    shell.click('Living Room TV')
    shell.see('Manual: Google Cast')
    options = shell.start_options()
    assert options['protocol'] == 'cast' and 'purpose' not in options, options


def test_back_to_work(shell):
    shell.click('Manual: Google Cast')
    shell.click('Work')
    shell.see('Work')
    assert shell.calls('SetPurpose')[-1] == ['work', '']
    shell.see('Stop Casting')
    shell.wait(lambda: '"choice":"work"' in shell.connection('living'), 'the choice to stay')


def test_purpose_failed(shell):
    shell.set_state('casting', purpose='work', purpose_failed='film',
                    protocol_failed='airplay', protocol_failed_reason='refused', **LIVING)
    shell.see('Film did not work. Still using Work.')


def test_choice_goes_away_with_the_cast(shell):
    for clicks, title in ((1, 'What are you casting?'), (2, 'Same TV, another way to send the picture.')):
        shell.set_state('casting', purpose='work', **LIVING)
        shell.click('Work')
        if clicks == 2:
            shell.click('Manual')
        shell.see(title)
        shell.set_state('stopped', reason='user')
        shell.see('Choose a TV')


def test_log(shell):
    complaints = shell.complaints('SetProtocol failed: ', 'SetPurpose failed: ')
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
