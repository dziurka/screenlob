# SPDX-License-Identifier: GPL-3.0-only
"""Another connection, suggested by the engine during a cast."""
import time

import driver

LIVING = {'device': 'living', 'mode': 'desktop', 'sound': 'tv', 'protocol': 'web'}


def test_start(shell):
    shell.start_engine()
    shell.open_menu()
    shell.click('Living Room TV')
    shell.click('Extra desktop')
    shell.casting()


def suggest(shell, way, **more):
    shell.set_state('casting', purpose='work', suggested=way, **{**LIVING, **more})


SUGGESTION = 'Is the picture falling behind? Try connecting through '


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


def test_no_useless_suggestion(shell):
    suggest(shell, 'web')
    assert 'Try' not in shell.menu(), 'in use already'


def test_suggestion_taken(shell):
    shell.stop_casting()
    shell.click('Living Room TV')
    shell.casting()
    suggest(shell, 'cast')
    shell.click('Try')
    shell.see('Waiting for the picture…')
    shell.casting()
    shell.see('Work')
    assert shell.calls('SetPurpose')[-1] == ['work', 'cast']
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
    shell.stop_casting()
    shell.click('Living Room TV')
    shell.casting()
    assert shell.start_options()['prefer'] == 'cast'


def test_tried_and_left(shell):
    shell.click('Work')
    shell.click('Film')
    shell.casting()
    suggest(shell, 'cast')
    shell.click('Try')
    shell.casting()
    shell.pick('Work', 'TV web browser')
    shell.see('Manual: TV web browser')
    assert '"prefer":{}' in shell.connection('living')


def test_suggestion_when_chosen_by_hand(shell):
    shell.set_state('casting', purpose='', suggested='cast', **LIVING)
    shell.click('Try')
    shell.casting()
    shell.see('Manual: Google Cast')
    assert shell.calls('SetProtocol')[-1] == ['cast']
    assert '"prefer":{}' in shell.connection('living')


def test_log(shell):
    complaints = shell.complaints('SetProtocol failed: ', 'SetPurpose failed: ')
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
