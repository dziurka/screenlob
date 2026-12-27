# SPDX-License-Identifier: GPL-3.0-only
"""One TV, two ways to reach it, changed in the settings between two casts."""
import package
from package import driver, wait_state
from tvs import Tv

PROFILE = package.HOME / 'browser'
tv = Tv('Pretend TV', cast=True, airplay=True, takes_sound=False,
        browser=f'firefox --headless --no-remote --profile {PROFILE}')


def choose(shell, protocol):
    package.connect_by(shell, protocol)
    # Our own app needs Google's library, and there is no internet here.
    shell.setting('use-dashcast', 'true')
    driver.time.sleep(0.5)      # the running Shell has to notice


def test_install(shell):
    package.browser_profile(PROFILE)
    package.install(shell)
    tv.switch_on()


def test_web(shell):
    choose(shell, 'web')
    shell.open_menu()
    shell.click('Pretend TV')
    shell.click('Copy of the screen')
    wait_state(shell, 'casting', 30, protocol='web', sound='tv')
    shell.see('Sound: TV')


def test_airplay_next(shell):
    # Nothing is restarted: neither the Shell nor the engine.
    owner = package.engine_owner(shell)
    choose(shell, 'airplay')
    assert package.state(shell)['protocol'] == 'web', 'a running cast is left alone'
    shell.click('Stop Casting')
    wait_state(shell, 'stopped', reason='user')
    shell.click('Pretend TV')
    shell.see('Enter the PIN')
    shell.js('T.type("1234")')
    wait_state(shell, 'casting', 15, protocol='airplay')
    assert package.engine_owner(shell) == owner


def test_sound_refused(shell):
    wait_state(shell, 'casting', sound='computer')
    shell.see('Sound: computer')
    shell.see('The TV refused it')
    shell.screenshot('1-sound-refused')
    assert package.chosen_output() != 'screenlob-output'
    shell.click('Sound: computer')
    driver.time.sleep(1)
    shell.see('The TV refused it')


def test_and_back(shell):
    choose(shell, 'web')
    shell.click('Stop Casting')
    wait_state(shell, 'stopped', reason='user')
    shell.click('Pretend TV')
    wait_state(shell, 'casting', 30, protocol='web', sound='tv')
    shell.see('Sound: TV')
    shell.click('Stop Casting')


def test_log(shell):
    complaints = shell.complaints()
    assert not complaints, '\n'.join(complaints)


try:
    driver.main(globals())
finally:
    tv.switch_off()
