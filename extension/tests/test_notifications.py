# SPDX-License-Identifier: GPL-3.0-or-later
"""Banners are hidden only for a copy of the screen, and always come back."""
import driver

LIVING = {'device': 'living', 'sound': 'tv', 'protocol': 'web'}


def cast(shell, mode):
    shell.set_state('casting', mode=mode, **LIVING)


def test_only_for_a_copy(shell):
    shell.start_engine()
    for mode, banners in (('desktop', True), ('mirror', False), ('window', True),
                          ('mirror', False)):
        cast(shell, mode)
        assert shell.banners() is banners, mode
    shell.set_state('reconnecting', mode='mirror', deadline=0, **LIVING)
    assert shell.banners() is False
    shell.set_state('stopped', reason='user')
    assert shell.banners() is True


def test_button(shell):
    cast(shell, 'mirror')
    shell.open_menu()
    shell.click('Notifications: muted')
    shell.see('Notifications: on')
    assert shell.banners() is True
    shell.click('Notifications: on')
    shell.see('Notifications: muted')
    assert shell.banners() is False
    shell.close_menu()


def test_switched_on_elsewhere(shell):
    shell.banners('true')
    assert shell.banners() is True, 'the last word is the user’s'
    shell.set_state('stopped', reason='user')
    assert shell.banners() is True


def test_disable_restores(shell):
    cast(shell, 'mirror')
    assert shell.banners() is False
    shell.extension('disable')
    assert shell.banners() is True
    shell.extension('enable')
    assert shell.banners() is False
    shell.set_state('stopped', reason='user')
    assert shell.banners() is True


def test_switched_off_in_settings(shell):
    shell.setting('mute-notifications', 'false')
    cast(shell, 'mirror')
    assert shell.banners() is True
    shell.set_state('stopped', reason='user')
    shell.setting('mute-notifications', 'true')


def test_own_do_not_disturb_is_kept(shell):
    shell.banners('false')
    cast(shell, 'mirror')
    shell.open_menu()
    shell.see('Do Not Disturb is on')
    shell.close_menu()
    shell.set_state('stopped', reason='user')
    assert shell.banners() is False
    shell.banners('true')


def test_engine_crash_restores(shell):
    cast(shell, 'mirror')
    assert shell.banners() is False
    shell.stop_engine()
    assert shell.banners() is True


def test_shell_crash(shell):
    for still_casting in (True, False):
        shell.start_engine()
        cast(shell, 'mirror')
        shell.kill()
        assert shell.banners() is False, 'nobody was there to restore it'
        if not still_casting:
            shell.stop_engine()
        shell.start()
        assert shell.banners() is not still_casting
        if still_casting:
            shell.set_state('stopped', reason='user')
            assert shell.banners() is True
            shell.stop_engine()


def test_log(shell):
    complaints = shell.complaints()
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
