# SPDX-License-Identifier: GPL-3.0-only
"""Banners are hidden only for a copy of the screen, and always come back."""
import driver

LIVING = {'device': 'living', 'sound': 'tv', 'protocol': 'web'}


def cast(shell, mode):
    shell.set_state('casting', mode=mode, **LIVING)


def banners_are(shell, value):
    shell.wait(lambda: shell.banners() is value, f'banners: {value}')


def test_only_for_a_copy(shell):
    shell.start_engine()
    for mode, banners in (('desktop', True), ('mirror', False), ('window', True),
                          ('mirror', False)):
        cast(shell, mode)
        banners_are(shell, banners)
    shell.set_state('reconnecting', mode='mirror', deadline=0, **LIVING)
    banners_are(shell, False)
    shell.set_state('stopped', reason='user')
    banners_are(shell, True)


def test_button(shell):
    cast(shell, 'mirror')
    shell.open_menu()
    shell.click('Notifications: muted')
    shell.see('Notifications: on')
    banners_are(shell, True)
    shell.click('Notifications: on')
    shell.see('Notifications: muted')
    banners_are(shell, False)
    shell.close_menu()


def test_switched_on_elsewhere(shell):
    shell.banners('true')
    banners_are(shell, True)
    shell.set_state('stopped', reason='user')
    banners_are(shell, True)


def test_disable_restores(shell):
    cast(shell, 'mirror')
    banners_are(shell, False)
    shell.extension('disable')
    banners_are(shell, True)
    shell.extension('enable')
    banners_are(shell, False)
    shell.set_state('stopped', reason='user')
    banners_are(shell, True)


def test_switched_off_in_settings(shell):
    shell.setting('mute-notifications', 'false')
    cast(shell, 'mirror')
    banners_are(shell, True)
    shell.set_state('stopped', reason='user')
    shell.setting('mute-notifications', 'true')


def test_own_do_not_disturb_is_kept(shell):
    shell.banners('false')
    cast(shell, 'mirror')
    shell.open_menu()
    shell.see('Do Not Disturb is on')
    shell.close_menu()
    shell.set_state('stopped', reason='user')
    banners_are(shell, False)
    shell.banners('true')


def test_engine_crash_restores(shell):
    cast(shell, 'mirror')
    banners_are(shell, False)
    shell.stop_engine()
    banners_are(shell, True)


def test_shell_crash(shell):
    for still_casting in (True, False):
        shell.start_engine()
        cast(shell, 'mirror')
        shell.kill()
        banners_are(shell, False)
        if not still_casting:
            shell.stop_engine()
        shell.start()
        assert shell.banners() is not still_casting
        if still_casting:
            shell.set_state('stopped', reason='user')
            banners_are(shell, True)
            shell.stop_engine()


def test_log(shell):
    complaints = shell.complaints()
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
