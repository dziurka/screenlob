# SPDX-License-Identifier: GPL-3.0-only
"""Another build takes over, without a login."""
import shutil
import time

import driver
from driver import EXTENSION, add_build, build, choose_build

LIVING = {'device': 'living', 'mode': 'desktop', 'sound': 'tv', 'protocol': 'web'}
first = build().name


def running(shell):
    return shell.js('T.loader._running?.name ?? null')


def wait_for(shell, name, seconds=5):
    shell.wait(lambda: running(shell) == name and shell.js('!!T.ext._opened'), name, seconds)
    shell.wait(lambda: (EXTENSION / 'running').read_text() == f'{name}\n', 'the note')


def traces(shell):
    """What a build has in the Shell; two would be one too many."""
    return shell.js('''[
        T.qs.menu._grid.get_children().filter(a => a.constructor.name.includes('ScreenlobTile')).length,
        T.qs._indicators.get_children().filter(a => a.constructor.name.includes('ScreenlobIndicator')).length,
        imports.gi.St.ThemeContext.get_for_stage(global.stage).get_theme().get_custom_stylesheets()
            .filter(file => file.get_path().includes('screenlob')).length,
        T.qs.menu._grid.get_n_children(), T.qs._indicators.get_n_children(),
        T.qs.menu._overlay.get_n_children()]''')


def test_start(shell):
    global before
    wait_for(shell, first)
    before = traces(shell)
    assert before[:3] == [1, 1, 1], before
    kind = shell.js('T.ext._tile.constructor.$gtype.name')
    assert kind == f'Screenlob-{first}-Tile'.replace('.', '_'), kind


def test_swap(shell):
    def change(folder):
        file = folder / 'ui/tile.js'
        file.write_text(file.read_text().replace("title: _('Cast')", "title: 'Newer'"))
        file = folder / 'stylesheet.css'
        file.write_text(file.read_text() + '.screenlob-row { padding: 33px; }\n')
    shell.start_engine()
    name = add_build('0.6.0', change)
    choose_build(name, first)
    wait_for(shell, name)
    assert shell.js('[T.ext._tile.title, T.ext.metadata["version-name"]]') == ['Newer', '0.6.0']
    assert traces(shell) == before, traces(shell)
    assert shell.engine.wait(5) is not None, 'the old engine has left'
    shell.start_engine()
    shell.open_menu()
    shell.see('Living Room TV')
    padding = shell.js('''(() => {
        const all = a => [a, ...a.get_children().flatMap(all)];
        return all(T.ext._tile.menu.actor).find(a => a.has_style_class_name?.('screenlob-row'))
            .get_theme_node().get_padding(imports.gi.St.Side.TOP);
    })()''')
    assert padding == 33, padding
    shell.screenshot('newer')


def test_waits_for_the_menu(shell):
    now = running(shell)
    choose_build(first, now)
    time.sleep(2)
    assert running(shell) == now and shell.js('T.ext._tile.menu.isOpen')
    shell.close_menu()
    wait_for(shell, first)
    assert shell.js('T.ext._tile.title') == 'Cast'


def test_waits_for_the_cast(shell):
    shell.start_engine()
    name = add_build('0.6.1')
    for state in ('connecting', 'needs_pin', 'casting', 'reconnecting'):
        shell.set_state(state, **LIVING)
        shell.wait(lambda: shell.js('T.ext._caster.active'), state)
        choose_build(name, first)
        time.sleep(1.5)
        assert running(shell) == first, state
        assert shell.engine.poll() is None, 'the engine goes on'

    # The screen is locked and unlocked.
    shell.extension('disable')
    assert running(shell) is None and shell.engine.poll() is None
    shell.extension('enable')
    time.sleep(1.5)
    assert running(shell) == first, 'still the same during the cast'

    shell.set_state('failed', reason='tv_lost')
    time.sleep(3)
    assert running(shell) == first and shell.js('T.notifications()'), 'time to read'
    wait_for(shell, name, 12)
    assert shell.engine.wait(5) is not None
    assert traces(shell) == before, traces(shell)


def test_ten_in_a_row(shell):
    memory = []
    for i in range(10):
        name = add_build(f'0.7.{i}')
        choose_build(name, first)
        wait_for(shell, name)
        assert shell.js('T.ext.metadata["version-name"]') == f'0.7.{i}'
        assert traces(shell) == before, traces(shell)
        shell.js('imports.system.gc(); true')
        status = open(f'/proc/{shell.process.pid}/status').read()
        memory.append(int(status.split('VmRSS:')[1].split()[0]) // 1024)
    print('memory in MB:', memory, flush=True)


def test_quick_changes(shell):
    names = [add_build(f'0.8.{i}') for i in range(4)]
    for name in names:
        choose_build(name, first)
        time.sleep(0.1)
    wait_for(shell, names[-1])
    time.sleep(1)
    assert running(shell) == names[-1] and traces(shell) == before


def test_removed_and_installed_again(shell):
    shell.extension('disable')
    copy = driver.DIR / 'copy'
    EXTENSION.rename(copy)
    time.sleep(0.5)
    assert running(shell) is None and traces(shell)[:3] == [0, 0, 0]
    EXTENSION.mkdir()
    for name in ('extension.js', 'prefs.js', 'metadata.json'):
        shutil.copy(copy / name, EXTENSION)
    shutil.copytree(copy / 'v' / first, EXTENSION / 'v' / first)
    choose_build(first)
    shell.extension('enable')
    wait_for(shell, first)
    assert traces(shell) == before


def test_log(shell):
    complaints = shell.complaints()
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
