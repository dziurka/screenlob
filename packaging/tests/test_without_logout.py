# SPDX-License-Identifier: GPL-3.0-only
"""The first installation in a running session, started with the line from install.sh."""
import package
from package import HOME, driver, run


def line_of(result):
    return next(line for line in result.stdout.splitlines() if line.startswith('const m=Main'))


def test_start_with_the_line(shell):
    shell.launch()
    package.unpack()
    result = run(HOME / 'unpacked/install.sh')
    assert result.returncode == 0 and 'To use it now, without logging out' in result.stdout, result
    # GNOME's console has Gio as well.
    shell.js("""(async () => {
        const {default: Gio} = await import('gi://Gio');
        new Function('Main', 'Gio', 'global', %r)(Main, Gio, global);
        return true;
    })()""" % line_of(result))
    shell.wait(shell.is_up, 'the extension')


def test_menu(shell):
    shell.js(driver.HELPERS)
    shell.js('Main.overview.hide()')
    shell.open_menu()
    shell.see('Choose a TV')
    shell.screenshot('menu')


def test_not_for_an_update(shell):
    """The loader is there now."""
    result = run(HOME / 'unpacked/install.sh')
    assert result.returncode == 0 and 'const m=' not in result.stdout, result
    assert 'need to log out' in result.stdout


def test_log(shell):
    shell.check_log()


driver.main(globals())
