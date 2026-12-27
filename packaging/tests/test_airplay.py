# SPDX-License-Identifier: GPL-3.0-only
"""The PIN, and a way of connecting that has no sound."""
import package
from package import driver, wait_state
from tvs import Tv

tv = Tv('Pretend TV', cast=False, airplay=True)


def test_install(shell):
    package.install(shell)
    tv.switch_on()


def test_wrong_pin(shell):
    shell.open_menu()
    shell.see('Will ask for a PIN the first time')
    shell.click('Pretend TV')
    shell.click('Copy of the screen')
    shell.see('Enter the PIN')
    shell.screenshot('1-pin')
    shell.js('T.type("9999")')
    wait_state(shell, 'stopped', reason='wrong_pin')
    shell.see('Pretend TV did not accept the PIN.')
    assert shell.js('T.notifications()') == ['Pretend TV did not accept the PIN.']
    assert shell.banners() is True


def test_right_pin(shell):
    shell.click('Pretend TV')
    shell.see('Enter the PIN')
    shell.js('T.type("1234")')
    wait_state(shell, 'casting', 15, protocol='airplay')
    shell.see('Stop Casting')
    shell.screenshot('2-airplay')


def test_sound_as_the_engine_says(shell):
    if package.state(shell)['sound'] == 'computer':
        shell.see('Sound: computer')
        shell.see('Not available with this connection')
    else:
        shell.see('Sound: TV')


def test_remembers_pairing(shell):
    shell.click('Stop Casting')
    wait_state(shell, 'stopped', reason='user')
    shell.see('Remembered: Copy of the screen')
    shell.click('Pretend TV')
    wait_state(shell, 'casting', 15)
    shell.click('Stop Casting')


def test_log(shell):
    complaints = shell.complaints('wrong_pin: ')
    assert not complaints, '\n'.join(complaints)


try:
    driver.main(globals())
finally:
    tv.switch_off()
