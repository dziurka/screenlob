# SPDX-License-Identifier: GPL-3.0-only
"""A new build that does not work: the old one goes on."""
import shutil
import time

import driver
from driver import EXTENSION, add_build, build, choose_build

first = build().name
EXPECTED = ('does not start', 'SyntaxError', 'on purpose', 'NOT_FOUND', 'metadata.json')


def running(shell):
    return shell.js('T.loader._running?.name ?? null')


def told(shell):
    return shell.js('''Main.messageTray.getSources().filter(s => s.title === 'Screenlob')
        .flatMap(s => s.notifications.map(n => n.title))''')


def goes_on(shell, name=first):
    """The old build is there, once, and works."""
    shell.wait(lambda: running(shell) == name, name)
    count = shell.js('''[T.qs.menu._grid, T.qs._indicators].map(box => box.get_children()
        .filter(a => /Screenlob(Tile|Indicator)/.test(a.constructor.name)).length)''')
    assert count == [1, 1], count
    assert shell.js(f'Main.extensionManager.lookup("{driver.UUID}").state') == 1
    if not shell.engine or shell.engine.poll() is not None:
        shell.start_engine()
    shell.open_menu()
    shell.see('Living Room TV')
    shell.close_menu()


def change(file, old, new):
    def work(folder):
        text = (folder / file).read_text()
        assert old in text
        (folder / file).write_text(text.replace(old, new))
    return work


def refused(shell, name):
    """Tries a build, and sees the old one say that it did not work."""
    shell.setting('updating-from', "'0.5.0'")
    choose_build(name, first)
    shell.wait(lambda: told(shell) == ['Screenlob could not be updated'], 'the news')
    goes_on(shell)
    shell.js('T.ext._updater._notifier.clear()')


def test_missing(shell):
    refused(shell, '0.6.0-0123abcd')


def test_nonsense(shell):
    refused(shell, add_build('0.6.1', lambda folder: (folder / 'extension.js').write_text('nonsense(')))


def test_enable_fails_at_once(shell):
    refused(shell, add_build('0.6.2', change(
        'extension.js', 'enable() {', "enable() {\n        throw new Error('on purpose');")))


def test_enable_fails_halfway(shell):
    refused(shell, add_build('0.6.3', change(
        'extension.js', '        // Only now ask', "        throw new Error('on purpose');\n        // Only now ask")))


def test_not_tried_again(shell):
    tried = shell.log_path.read_text().count('on purpose')
    shell.extension('disable')
    shell.extension('enable')
    time.sleep(1)
    goes_on(shell)
    assert shell.log_path.read_text().count('on purpose') == tried


def test_strange_file(shell):
    for text in ('', '\n', '../../x\n', '0.6.2\n', 'v/0.6.2-00000001\n'):
        (EXTENSION / 'current').write_text(text)
        time.sleep(0.7)
        assert running(shell) == first, text
    (EXTENSION / 'current').unlink()
    time.sleep(0.7)
    assert running(shell) == first
    choose_build(first)
    goes_on(shell)


def test_good_one_after_a_bad_one(shell):
    name = add_build('0.6.4')
    choose_build(name, first)
    goes_on(shell, name)


def test_login_with_a_bad_one(shell):
    bad = add_build('0.6.5', change(
        'extension.js', '        // Only now ask', "        throw new Error('on purpose');\n        // Only now ask"))
    choose_build(bad, '0.6.6-0123abcd', first)
    shell.kill()
    shell.stop_engine()
    shell.start()
    goes_on(shell)


def test_login_with_none(shell):
    shutil.rmtree(EXTENSION / 'v')
    shell.kill()
    try:
        shell.start()
    except AssertionError:
        pass
    assert shell.js(f'Main.extensionManager.lookup("{driver.UUID}").state') == 3, 'GNOME tells of it'


def test_log(shell):
    complaints = shell.complaints(*EXPECTED, 'No build of Screenlob')
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
