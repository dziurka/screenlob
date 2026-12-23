# SPDX-License-Identifier: GPL-3.0-or-later
"""The connection is lost and nobody does anything: half a minute, in real time."""
import driver


def test_lost_for_good(shell):
    shell.start_engine()
    shell.open_menu()
    shell.click('Kitchen TV (loses signal)')
    shell.click('Copy of the screen')
    shell.see('Stop Casting')
    shell.see('Connection lost', 12)
    assert shell.banners() is False
    shell.see('Could not connect to Kitchen TV', 33)
    assert len(shell.js('T.notifications()')) == 1
    assert shell.banners() is True


def test_log(shell):
    complaints = shell.complaints('fake: ')
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
