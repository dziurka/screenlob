# SPDX-License-Identifier: GPL-3.0-only
"""What is said while connecting, and the spinner."""
import time

import driver

LIVING = {'device': 'living', 'mode': 'desktop', 'sound': 'tv', 'protocol': 'web'}


def animations(shell, value):
    shell.gsettings('set', 'org.gnome.desktop.interface', 'enable-animations', value)
    time.sleep(0.5)


def test_loader_in_the_list(shell):
    shell.start_engine()
    shell.hide_tvs('living', 'silent', 'pin', 'flaky', 'dead')
    animations(shell, 'true')
    shell.open_menu()
    shell.see('Looking for TVs…')
    shell.wait(lambda: shell.js('T.turning()'), 'the spinner')
    shell.hide_tvs()
    shell.js('T.ext._caster.engine.startDiscovery()')
    shell.see('Garage TV')
    assert shell.js('T.turning()') is None


def test_from_the_click_to_the_picture(shell):
    """The spinner is there at once, and nothing closes the menu."""
    shell.click('Living Room TV')
    shell.see('What to show?')
    shell.js("""(() => {
        T.seen = [];
        T.watch = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 5, () => {
            const tile = T.ext._tile;
            const now = `${tile.castMenu._viewName} ${T.turning()} ` +
                `${tile.menu.isOpen && T.qs.menu.isOpen} ${tile.subtitle}`;
            if (now !== T.seen.at(-1))
                T.seen.push(now);
            return true;
        });
        return true;
    })()""")
    shell.click('Extra desktop')
    shell.see('Stop Casting')
    shell.js('GLib.source_remove(T.watch)')
    seen = shell.js('T.seen')
    assert [line.split()[0] for line in seen][-1] == 'casting', seen
    connecting = [line for line in seen if line.startswith('connecting ')]
    assert connecting and all(line == 'connecting true true Connecting…'
                              for line in connecting), seen
    assert not any(line.startswith('list') for line in seen), seen
    shell.click('Stop Casting')
    shell.see('Choose a TV')


def test_steps(shell):
    for step, text in (('finding', 'Looking for the TV…'),
                       ('opening', 'Opening the picture on the TV…'),
                       ('waiting_for_picture', 'Waiting for the picture…'),
                       ('something_new', 'Connecting…')):
        shell.set_state('connecting', step=step, **LIVING)
        shell.see(text)
        assert shell.js('T.turning()')
    shell.set_state('connecting', **LIVING)
    shell.see('Connecting…')
    shell.set_state('reconnecting', deadline=int(time.time()) + 20, **LIVING)
    shell.see('Connecting again…')
    assert shell.js('T.turning()')


def test_still_when_nobody_looks(shell):
    spinner = 'T.ext._tile.castMenu._view._loader._spinner._playing'
    assert shell.js(spinner)
    shell.close_menu()
    shell.wait(lambda: not shell.js(spinner), 'the spinner to stop')
    shell.open_menu()
    shell.wait(lambda: shell.js(spinner), 'the spinner to go on')


def test_less_motion(shell):
    motion = ('set', 'org.gnome.desktop.a11y.interface', 'reduced-motion')
    shell.gsettings(*motion, 'reduce')
    shell.wait(lambda: shell.js('T.turning()') is False, 'the spinner to stop')
    shell.gsettings(*motion, 'no-preference')
    shell.wait(lambda: shell.js('T.turning()'), 'the spinner to go on')
    animations(shell, 'false')
    shell.wait(lambda: shell.js('T.turning()') is False, 'the spinner to stop')
    shell.see('Connecting again…')
    shell.click('Stop')
    shell.see('Choose a TV')


def test_log(shell):
    complaints = shell.complaints('SetProtocol failed: ', 'SetPurpose failed: ')
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
