# SPDX-License-Identifier: GPL-3.0-only
"""Another connection, suggested by the engine during a cast."""
import time

import driver
from driver import LIVING


def test_start(shell):
    shell.start_engine()
    shell.open_menu()
    shell.click('Living Room TV')
    shell.click('Extra desktop')
    shell.casting()


def suggest(shell, way, **more):
    shell.set_state('casting', purpose='work', suggested=way, **{**LIVING, **more})


SUGGESTION = 'Is the picture falling behind? Try connecting through '


def suggested(shell):
    return 'Try' in shell.menu() or any(SUGGESTION in text for text in shell.menu())


def test_suggestion_kept(shell):
    assert not any(SUGGESTION in text for text in shell.menu())
    before = len(shell.calls('SetPurpose'))
    suggest(shell, 'cast')
    shell.see(SUGGESTION + 'Google Cast.')
    time.sleep(1)
    assert len(shell.calls('SetPurpose')) == before, 'nothing switches by itself'
    shell.click('Keep')
    shell.wait(lambda: 'Try' not in shell.menu(), 'the question to go')
    suggest(shell, 'cast')
    assert 'Try' not in shell.menu()


def test_suggestion_that_fails(shell):
    suggest(shell, 'airplay')
    shell.see(SUGGESTION + 'AirPlay.')
    shell.click('Try')
    shell.see('AirPlay did not work. Still using TV web browser.')
    assert shell.calls('SetPurpose')[-1] == ['work', 'airplay']
    assert '"prefer":{}' in shell.connection('living')
    suggest(shell, 'airplay')
    assert 'Try' not in shell.menu(), 'not again in the same cast'


def test_suggestion_that_passes(shell):
    """All is well again, so the engine takes it back."""
    # The two before were turned down.
    cast_again(shell)
    before = shell.connection('living')
    asked = len(shell.calls('SetPurpose'))
    suggest(shell, 'cast')
    shell.see('Try')
    suggest(shell, '')
    shell.wait(lambda: not suggested(shell), 'the question to go', 1)
    suggest(shell, 'cast')
    shell.see('Try')
    shell.js('T.qs.menu.close()')
    suggest(shell, '')
    shell.open_menu()
    assert not suggested(shell)
    assert shell.connection('living') == before
    assert len(shell.calls('SetPurpose')) == asked


def test_trial_outlasts_the_suggestion(shell):
    try_cast(shell)
    before = shell.connection('living')
    for way in ('web', ''):
        suggest(shell, way, protocol='cast')
        time.sleep(.5)
        shell.see('Keep')
        shell.see('Back')
    shell.js('T.qs.menu.close()')
    shell.open_menu()
    shell.see('Keep')
    assert shell.connection('living') == before
    shell.click('Back')
    shell.wait(lambda: shell.js('T.ext._caster.state.protocol') == 'web', 'the way before')
    shell.casting()


def test_no_useless_suggestion(shell):
    suggest(shell, 'web')
    assert 'Try' not in shell.menu(), 'in use already'


def cast_again(shell):
    shell.stop_casting()
    shell.click('Living Room TV')
    shell.casting()


def try_cast(shell, purpose='work'):
    shell.set_state('casting', purpose=purpose, suggested='cast', **LIVING)
    shell.click('Try')
    shell.see('Waiting for the picture…')
    shell.casting()
    shell.see('Same TV, another way to send the picture.')
    shell.see('Keep')
    assert 'Try' not in shell.menu()


def way(shell):
    return shell.js('T.ext._caster.state.protocol')


def test_no_answer_saves_nothing(shell):
    cast_again(shell)
    try_cast(shell)
    assert shell.calls('SetPurpose')[-1] == ['work', 'cast']
    assert '"prefer":{}' in shell.connection('living')
    cast_again(shell)
    assert '"prefer":{}' in shell.connection('living')
    assert 'prefer' not in shell.start_options() and way(shell) == 'web'
    assert 'Keep' not in shell.menu()


def test_tried_and_left(shell):
    try_cast(shell)
    shell.click('Back')
    shell.wait(lambda: way(shell) == 'web', 'the way before')
    shell.casting()
    shell.see('Work')
    assert 'Keep' not in shell.menu()
    assert shell.calls('SetPurpose')[-1] == ['work', 'web']
    assert '"prefer":{}' in shell.connection('living')


def test_other_purpose_ends_the_trial(shell):
    try_cast(shell)
    shell.click('Work')
    shell.click('Film')
    shell.casting()
    assert 'Keep' not in shell.menu()
    shell.click('Film')
    shell.click('Work')
    shell.casting()
    assert shell.calls('SetPurpose')[-1] == ['work', '']
    assert '"prefer":{}' in shell.connection('living')


def test_suggestion_kept_for_good(shell):
    try_cast(shell)
    shell.click('Keep')
    shell.wait(lambda: 'Keep' not in shell.menu(), 'the question to go')
    assert '"prefer":{"work":"cast"}' in shell.connection('living')
    # The other purpose has an order of its own.
    shell.click('Work')
    shell.click('Film')
    shell.casting()
    assert shell.calls('SetPurpose')[-1] == ['film', '']
    shell.click('Film')
    shell.click('Work')
    shell.casting()
    assert shell.calls('SetPurpose')[-1] == ['work', 'cast']
    cast_again(shell)
    assert shell.start_options()['prefer'] == 'cast' and way(shell) == 'cast'


def test_same_way_by_hand_keeps_it(shell):
    shell.pick('Work', 'Google Cast')
    shell.see('Manual: Google Cast')
    shell.wait(lambda: '"choice":"cast"' in shell.connection('living'), 'the choice to stay')
    assert '"prefer":{"work":"cast"}' in shell.connection('living')
    shell.click('Manual: Google Cast')
    shell.click('Work')
    shell.casting()


def test_other_way_by_hand_forgets_it(shell):
    # Kept in an earlier cast, and for the other purpose too.
    try_cast(shell, 'film')
    shell.click('Keep')
    shell.wait(lambda: '"film":"cast"' in shell.connection('living'), 'both')
    assert '"work":"cast"' in shell.connection('living')
    cast_again(shell)
    shell.pick('Film', 'TV web browser')
    shell.see('Manual: TV web browser')
    shell.casting()
    shell.wait(lambda: '"prefer":{}' in shell.connection('living'), 'it to be forgotten')
    shell.click('Manual: TV web browser')
    shell.click('Work')
    shell.casting()
    shell.see('Work')
    assert shell.calls('SetPurpose')[-1] == ['work', ''] and way(shell) == 'web'
    cast_again(shell)
    assert 'prefer' not in shell.start_options() and way(shell) == 'web'


def test_suggestion_when_chosen_by_hand(shell):
    shell.pick('Work', 'TV web browser')
    shell.see('Manual: TV web browser')
    shell.wait(lambda: '"choice":"web"' in shell.connection('living'), 'the choice to stay')
    for answer, choice in (('Back', 'web'), ('Keep', 'cast')):
        shell.set_state('casting', purpose='', suggested='cast', **LIVING)
        shell.click('Try')
        shell.casting()
        shell.see('Manual: Google Cast')
        assert shell.calls('SetProtocol')[-1] == ['cast']
        assert '"choice":"web"' in shell.connection('living'), 'not before the answer'
        shell.click(answer)
        shell.wait(lambda: way(shell) == choice, 'the way')
        shell.casting()
        shell.wait(lambda: f'"choice":"{choice}"' in shell.connection('living'), 'the choice')
    assert '"prefer":{}' in shell.connection('living')


def test_log(shell):
    shell.check_log('SetProtocol failed: ', 'SetPurpose failed: ')


driver.main(globals())
