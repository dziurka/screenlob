# SPDX-License-Identifier: GPL-3.0-only
"""Several broken updates in a row: the build that works must stay within reach."""
import os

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
    good = shell.running_build()
    for number in range(1, 5):
        folder = HOME / f'broken-{number}'
        package.unpack(folder)
        name = package.relabel(folder, f'1.1.{number}', break_it)
        assert run(folder / 'install.sh').returncode == 0
        shell.wait(lambda: f'Screenlob {name} does not start' in shell.log_path.read_text(),
                   'the update to fail')
        shell.wait(lambda: shell.running_build() == good, 'the old build')
        names = named()
        assert names[:2] == [name, good], names
        assert len(names) == len(set(names)) <= 3, names
        assert all((EXTENSION / 'v' / each).is_dir() for each in names), names


def test_after_login(shell):
    good = shell.running_build()
    shell.kill()
    shell.start()
    assert shell.running_build() == good


def test_same_build_again(shell):
    """The one that runs is named once, also when it is what gets installed."""
    good = shell.running_build()
    assert run(HOME / 'unpacked/install.sh').returncode == 0
    names = named()
    assert names[0] == good and names.count(good) == 1, names


def test_without_the_list(shell):
    """The build that runs stays, and the next one takes over all the same."""
    good = shell.running_build()
    folder = HOME / 'after-the-list'
    package.unpack(folder)
    name = package.relabel(folder, '1.1.5')
    (EXTENSION / 'current').unlink()
    assert run(folder / 'install.sh').returncode == 0
    assert named() == [name, good], named()
    assert (EXTENSION / 'v' / good).is_dir()
    shell.wait(lambda: shell.running_build() == name, 'the new build')
    assert run(HOME / 'unpacked/install.sh').returncode == 0
    shell.wait(lambda: shell.running_build() == good, 'the first build')


def test_without_awk(shell):
    """A missing program must not leave an empty list."""
    good = shell.running_build()
    helpers = HOME / 'no-awk'
    helpers.mkdir()
    (helpers / 'awk').write_text('#!/bin/sh\nexit 127\n')
    (helpers / 'awk').chmod(0o755)
    before = named()
    result = run(HOME / 'unpacked/install.sh', env={**os.environ, 'PATH': f'{helpers}:{os.environ["PATH"]}'})
    assert result.returncode == 0 and named()[0] == good and named() == before, named()


def test_log(shell):
    shell.check_log(*EXPECTED)


driver.main(globals())
