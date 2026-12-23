# SPDX-License-Identifier: GPL-3.0-or-later
"""The engine leaves by itself after a minute without work, and nobody complains."""
import time

import package
from package import driver


def test_leaves_when_idle(shell):
    package.install(shell)
    shell.open_menu()
    shell.wait(lambda: package.engine_runs(shell), 'the engine')
    time.sleep(4)
    shell.close_menu()
    assert package.engine_runs(shell)
    shell.wait(lambda: not package.engine_runs(shell), 'the engine to leave', 75)
    assert shell.js('T.notifications()') == []
    assert shell.js('T.tile()')[1] == 'Off'
    shell.open_menu()
    shell.wait(lambda: package.engine_runs(shell), 'the engine again')
    assert shell.menu()[0] == 'Cast to a TV'


def test_log(shell):
    complaints = shell.complaints()
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
