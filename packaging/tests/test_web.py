# SPDX-License-Identifier: GPL-3.0-only
"""The way it goes on a Samsung TV: automatic choice, a page in the TV's browser."""
import package
from package import driver, wait_state
from tvs import Tv

PROFILE = package.HOME / 'browser'
tv = Tv('Pretend TV', browser=f'firefox --headless --no-remote --profile {PROFILE}')


def test_install(shell):
    package.browser_profile(PROFILE)
    package.install(shell)
    # Our own app needs Google's library, and there is no internet here.
    shell.setting('use-dashcast', 'true')
    tv.switch_on()


def test_automatic(shell):
    shell.open_menu()
    shell.click('Pretend TV')
    shell.click('Copy of the screen')
    wait_state(shell, 'casting', 30, protocol='web', sound='tv')
    shell.see('Stop Casting')
    shell.screenshot('1-web')
    shell.click('Extra desktop')
    wait_state(shell, 'casting', mode='desktop')
    shell.click('Stop Casting')
    wait_state(shell, 'stopped', reason='user')


def test_log(shell):
    complaints = shell.complaints()
    assert not complaints, '\n'.join(complaints)


try:
    driver.main(globals())
finally:
    tv.switch_off()
