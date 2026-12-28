# SPDX-License-Identifier: GPL-3.0-only
"""A build that hangs, which must not hold up the others."""
import driver
from driver import EXTENSION, add_build, build, change, choose_build

first = build().name
NEVER_STARTS = change('extension.js', 'enable() {', '''enable() {
        this._enable();
        return new Promise(() => {});
    }

    _enable() {''')
STARTS_LATE = change('extension.js', 'enable() {', '''async enable() {
        await new Promise(resolve => setTimeout(resolve, 11000));
        this._enable();
        globalThis.late = true;
    }

    _enable() {''')
NEVER_STOPS = change('extension.js', 'disable() {', '''disable() {
        this._disable();
        return new Promise(() => {});
    }

    _disable() {''')


def tiles(shell):
    return shell.js("""T.qs.menu._grid.get_children()
        .filter(a => a.constructor.name.includes('ScreenlobTile')).length""")


def test_never_starts(shell):
    name = add_build('0.6.0', NEVER_STARTS)
    choose_build(name, first)
    shell.wait(lambda: shell.running_build() == name, 'the start')
    shell.takes_over(first, 15)
    assert tiles(shell) == 1

    choose_build(add_build('0.6.1'), first)
    shell.wait(lambda: (shell.running_build() or '').startswith('0.6.1'), 'a good one')


def test_starts_late(shell):
    choose_build(first)
    shell.takes_over(first)
    choose_build(add_build('0.6.2', STARTS_LATE), first)
    shell.wait(lambda: shell.running_build() != first, 'the start')
    shell.takes_over(first, 15)
    shell.wait(lambda: shell.js('globalThis.late ?? false'), 'the late one')
    shell.wait(lambda: tiles(shell) == 1, 'its tile to go')
    assert shell.running_build() == first
    assert (EXTENSION / 'running').read_text() == f'{first}\n'


def test_login(shell):
    choose_build(add_build('0.6.3', NEVER_STARTS), first)
    shell.login()
    shell.takes_over(first, 15)
    assert tiles(shell) == 1


def test_never_stops(shell):
    name = add_build('0.6.4', NEVER_STOPS)
    choose_build(name, first)
    shell.takes_over(name)
    choose_build(first, name)
    shell.takes_over(first, 15)

    # It is waited for only once.
    shell.off_and_on()
    shell.takes_over(first)


def test_switched_off_while_it_waits(shell):
    name = add_build('0.6.5', NEVER_STOPS)
    choose_build(name, first)
    shell.takes_over(name)
    shell.js("""(() => {
        T.done = false;
        T.loader.disable();
        T.loader.enable().then(() => (T.done = true));
        return true;
    })()""")
    shell.wait(lambda: shell.js('T.loader._limitId') > 0, 'the wait')
    # GNOME 51 takes a promise from disable() for an error.
    assert shell.js('T.loader.disable() === undefined && T.loader._limitId === 0')
    shell.wait(lambda: shell.js('T.done'), 'enable() to end', 2)
    assert shell.running_build() is None
    shell.js('(() => { T.loader.enable(); return true; })()')
    shell.takes_over(name, 15)


def test_switched_off_while_it_loads(shell):
    """What went on before then must not take the place of the wait that is on now."""
    name = shell.running_build()
    shell.js("""(() => {
        const {loader} = T;
        T.done = false;
        loader._load = async wanted => {
            delete loader._load;
            const loaded = await loader._load(wanted);
            loader.disable();
            loader.enable().then(() => (T.done = true));
            await new Promise(resolve => setTimeout(resolve, 500));
            T.loaded = true;
            return loaded;
        };
        loader.disable();
        loader.enable();
        return true;
    })()""")
    shell.wait(lambda: shell.js('T.loaded ?? false') and shell.js('T.loader._limitId') > 0, 'the wait')
    shell.js('(() => { T.loader.disable(); return true; })()')
    shell.wait(lambda: shell.js('T.done'), 'enable() to end', 2)
    shell.js('(() => { T.loader.enable(); return true; })()')
    shell.takes_over(name, 15)


def test_log(shell):
    shell.check_log('does not start', 'takes too long', 'does not stop')


driver.main(globals())
