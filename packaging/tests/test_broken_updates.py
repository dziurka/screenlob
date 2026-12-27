# SPDX-License-Identifier: GPL-3.0-only
"""Several broken updates in a row: the build that works must stay within reach."""
import package
from package import EXTENSION, HOME, driver, run

EXPECTED = ('does not start', 'on purpose')


def break_it(build):
    file = build / 'extension.js'
    text = file.read_text()
    assert 'enable() {' in text
    file.write_text(text.replace('enable() {', "enable() {\n        throw new Error('on purpose');"))


def named():
    return (EXTENSION / 'current').read_text().split()


def test_install(shell):
    package.install(shell)


def test_broken_updates(shell):
    good = package.running(shell)
    for number in range(1, 5):
        folder = HOME / f'broken-{number}'
        package.unpack(folder)
        name = package.relabel(folder, f'0.9.{number}', break_it)
        assert run(folder / 'install.sh').returncode == 0
        shell.wait(lambda: f'Screenlob {name} does not start' in shell.log_path.read_text(),
                   'the update to fail')
        shell.wait(lambda: package.running(shell) == good, 'the old build')
        names = named()
        assert names[:2] == [name, good], names
        assert len(names) == len(set(names)) <= 3, names
        assert all((EXTENSION / 'v' / each).is_dir() for each in names), names


def test_after_login(shell):
    good = package.running(shell)
    shell.kill()
    shell.start()
    assert package.running(shell) == good


def test_same_build_again(shell):
    """The one that runs is named once, also when it is what gets installed."""
    good = package.running(shell)
    assert run(HOME / 'unpacked/install.sh').returncode == 0
    names = named()
    assert names[0] == good and names.count(good) == 1, names


def test_log(shell):
    complaints = shell.complaints(*EXPECTED)
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
