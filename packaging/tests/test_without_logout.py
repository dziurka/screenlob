# SPDX-License-Identifier: GPL-3.0-only
"""The first installation in a running session, started with the line from install.sh."""
import json

import package
from package import HOME, driver, run

LINE = "(await import('"


def line_of(result):
    return next(line for line in result.stdout.splitlines() if line.startswith(LINE))


def in_the_console(shell, line):
    """Runs it as GNOME's console does, and returns the answer."""
    answers = 'Main.lookingGlass._resultsArea.get_n_children()'
    before = shell.js(f"""(() => {{
        Main.createLookingGlass().open();
        const before = {answers};
        Main.lookingGlass._evaluate({json.dumps(line)}).catch(logError);
        return before;
    }})()""")
    shell.wait(lambda: shell.js(answers) > before, 'an answer')
    return shell.js('String(Main.lookingGlass._resultsArea.get_last_child().o)')


def check_menu(shell):
    shell.wait(lambda: shell.js('T.qs.menu.isOpen && !Main.lookingGlass._open'), 'the menu')
    tiles = "T.qs.menu._grid.get_children().filter(c => c.title === 'Cast' && c.visible).length"
    assert shell.js(tiles) == 1


def test_start_with_the_line(shell):
    shell.launch()
    package.unpack()
    result = run(HOME / 'unpacked/install.sh')
    assert result.returncode == 0 and 'You can start Screenlob right now' in package.said(result), result
    shell.line = line_of(result)
    assert 'Screenlob is ready' in in_the_console(shell, shell.line)
    assert shell.is_up()
    shell.js(driver.HELPERS)
    check_menu(shell)
    shell.screenshot('menu')


def test_again(shell):
    shell.js('T.qs.menu.close()')
    assert 'Screenlob is ready' in in_the_console(shell, shell.line)
    check_menu(shell)
    shell.js('T.qs.menu.close()')


def test_menu(shell):
    shell.js('Main.overview.hide()')
    shell.open_menu()
    shell.see('Choose a TV')


def test_not_for_an_update(shell):
    """The loader is there now."""
    result = run(HOME / 'unpacked/install.sh')
    assert result.returncode == 0 and LINE not in result.stdout, result
    assert 'No need to log out' in package.said(result)


def test_log(shell):
    shell.check_log()


driver.main(globals())
