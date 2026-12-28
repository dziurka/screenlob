# SPDX-License-Identifier: GPL-3.0-only
"""What the loader has to get right without ever being changed."""
import subprocess

import driver
from driver import EXTENSION, add_build, build, change, choose_build

first = build().name
FAILS = ('extension.js', 'enable() {', "enable() {\n        throw 'on purpose';")


def takes_over(shell, name):
    shell.wait(lambda: shell.running_build() == name and shell.js('!!T.ext._opened'), name)
    shell.wait(lambda: (EXTENSION / 'running').read_text() == f'{name}\n', 'the note')


def login(shell):
    shell.kill()
    shell.start()


def says_its_name(folder):
    file = folder / 'prefs.js'
    file.write_text(file.read_text() + "\nprinterr(`PREFERENCES ${import.meta.url.split('/').at(-2)}`);\n")


def preferences_from():
    process = subprocess.Popen(driver.preferences('show', 'top'), text=True,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    assert process.stdout.readline().startswith('cut')
    process.kill()
    return [line.split()[1] for line in process.communicate()[1].splitlines()
            if line.startswith('PREFERENCES')]


def test_preferences_of_the_one_that_runs(shell):
    good = add_build('0.6.0', says_its_name)
    choose_build(good, first)
    takes_over(shell, good)
    assert preferences_from() == [good]

    bad = add_build('0.6.1', change(*FAILS))    # a copy of the good one
    choose_build(bad, good, first)
    shell.wait(lambda: f'Screenlob {bad} does not start' in shell.log_path.read_text(), 'the failure')
    shell.wait(lambda: shell.running_build() == good, 'the good one')
    assert preferences_from() == [good]


def test_preferences_without_a_note(shell):
    note = EXTENSION / 'running'
    for text in ('', '0.0.1-0123abcd\n', '../../x\n'):
        note.write_text(text)
        assert preferences_from() == [(EXTENSION / 'current').read_text().split()[0]], text
    note.unlink()
    assert preferences_from()


def test_login_after_a_thrown_text(shell):
    """The bad one is still the first in "current"."""
    login(shell)
    shell.wait(lambda: (shell.running_build() or '').startswith('0.6.0-'), 'the good one')


def test_more_after_the_name(shell):
    name = add_build('0.7.0-beta.1')
    (EXTENSION / 'current').write_text(f'{name} channel=beta\r\n{first} something else\n')
    takes_over(shell, name)


def test_cannot_tell_when_to_stop(shell):
    name = add_build('0.7.1', change('extension.js', 'async readyToSwap() {',
                                     "async readyToSwap() {\n        throw new Error('on purpose');"))
    choose_build(name, first)
    takes_over(shell, name)
    choose_build(first, name)
    takes_over(shell, first)


def test_slow_to_stop(shell):
    """The next one starts only when the last one is done."""
    name = add_build('0.7.2', change('extension.js', 'disable() {', '''async disable() {
        this._disable();
        await new Promise(resolve => setTimeout(resolve, 500));
        globalThis.stopped = !Main.panel.statusArea.quickSettings.menu._grid.get_children()
            .some(a => a.constructor.name.includes('ScreenlobTile'));
    }

    _disable() {'''))
    choose_build(name, first)
    takes_over(shell, name)
    choose_build(first, name)
    takes_over(shell, first)
    assert shell.js('globalThis.stopped') is True


def off_and_on(shell):
    """In one go, as GNOME does when another extension is switched off."""
    shell.js('(() => { T.loader.disable(); T.loader.enable(); return true; })()')


def test_off_and_on_while_it_stops(shell):
    def slow(folder):
        change('extension.js', 'disable() {', '''async disable() {
        this._disable();
        await new Promise(resolve => setTimeout(resolve, 500));
        globalThis.order.push('stopped');
    }

    _disable() {''')(folder)
        change('extension.js', 'enable() {', "enable() {\n        globalThis.order.push('started');")(folder)
    shell.js('(() => { globalThis.order = []; return true; })()')
    name = add_build('0.7.3', slow)
    choose_build(name, first)
    takes_over(shell, name)
    off_and_on(shell)
    shell.wait(lambda: len(shell.js('globalThis.order')) >= 3, 'the next start')
    assert shell.js('globalThis.order') == ['started', 'stopped', 'started']
    choose_build(first, name)
    takes_over(shell, first)


def test_off_and_on_while_it_starts(shell):
    """That a start was cut short does not make a build a bad one."""
    name = add_build('0.7.4', change('extension.js', 'enable() {', '''async enable() {
        globalThis.starts = (globalThis.starts ?? 0) + 1;
        await new Promise(resolve => setTimeout(resolve, 500));
        if (this._off)
            throw new Error('on purpose');
        this._enable();
    }

    disable() {
        this._off = true;
        this._disable();
    }

    _enable() {'''))
    file = EXTENSION / 'v' / name / 'extension.js'
    before, after = file.read_text().rsplit('    disable() {', 1)
    file.write_text(f'{before}    _disable() {{{after}')
    choose_build(name)
    shell.wait(lambda: shell.js('globalThis.starts ?? 0') == 1, 'the first start')
    off_and_on(shell)
    takes_over(shell, name)
    # By now the first start has failed.
    off_and_on(shell)
    takes_over(shell, name)
    choose_build(first, name)
    takes_over(shell, first)


def test_login_without_current(shell):
    (EXTENSION / 'current').unlink()
    login(shell)
    assert shell.running_build() == first
    choose_build(first)


def test_nothing_works_until_it_is_installed_again(shell):
    (EXTENSION / 'v').rename(EXTENSION / 'away')
    login(shell)
    assert shell.running_build() is None
    (EXTENSION / 'away').rename(EXTENSION / 'v')
    choose_build(first)
    takes_over(shell, first)
    shell.extension('disable')
    shell.extension('enable')
    takes_over(shell, first)


def test_without_a_monitor(shell):
    shell.extension('disable')
    shell.js('''(() => {
        const type = Object.getPrototypeOf(T.loader.dir);
        type.monitor_file = () => { throw new Error('on purpose'); };
        return true;
    })()''')
    shell.extension('enable')
    takes_over(shell, first)


def test_log(shell):
    shell.check_log('does not start', 'on purpose', 'No build of Screenlob',
                    'cannot tell when to stop', 'cannot see updates')


driver.main(globals())
