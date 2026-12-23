# SPDX-License-Identifier: GPL-3.0-or-later
"""Takes a picture of every screen. Not a test: look at them yourself.

    LANG=pl_PL.UTF-8 tests/hidden-shell.sh FOLDER python3 tests/pictures.py [light]
"""
import subprocess
import sys
import time

import driver

LIVING = {'device': 'living', 'mode': 'mirror', 'sound': 'tv', 'protocol': 'web'}


def main():
    shell = driver.Shell()
    style = 'prefer-light' if 'light' in sys.argv else 'prefer-dark'
    shell.gsettings('set', 'org.gnome.desktop.interface', 'color-scheme', style)
    shell.start()
    window = driver.window('Holiday photos')
    shell.js('T.qs.menu.open()')
    shell.screenshot('01-tile-off')
    shell.open_menu()
    shell.screenshot('02-no-engine')
    shell.start_engine()
    time.sleep(1.2)
    shell.screenshot('03-list')
    page_of = "T.ext._tile.castMenu._go({name: '%s', remember: true, " \
              "tv: T.ext._caster.engine.devices[4]})"
    shell.js(page_of % 'mode')
    shell.screenshot('04-mode')
    shell.js(page_of % 'window')
    shell.screenshot('05-window')
    shell.js('T.ext._tile.castMenu._go(null)')

    shell.set_state('connecting', **LIVING)
    shell.screenshot('06-connecting')
    shell.set_state('needs_pin', reason='wrong_pin', **{**LIVING, 'device': 'pin'})
    shell.js('T.type("12")')
    shell.screenshot('07-pin')
    shell.set_state('casting', **{**LIVING, 'mode': 'desktop'})
    shell.screenshot('08-desktop')
    shell.set_state('casting', **LIVING)
    shell.screenshot('09-mirror')
    shell.js('T.ext._muter.toggle()')
    shell.set_state('casting', **{**LIVING, 'sound': 'computer'})
    shell.screenshot('10-mirror-other-way')
    shell.set_state('casting', device='silent', mode='window', protocol='airplay')
    shell.screenshot('11-no-sound')
    shell.close_menu()
    shell.js('T.qs.menu.open()')
    shell.screenshot('12-tile-window')
    shell.open_menu()
    shell.set_state('reconnecting', deadline=int(time.time()) + 21,
                    **{**LIVING, 'mode': 'desktop'})
    shell.screenshot('13-reconnecting')
    shell.close_menu()
    shell.screenshot('14-bar-reconnecting')
    shell.set_state('stopped', reason='tv_unreachable', **{**LIVING, 'mode': 'desktop'})
    shell.screenshot('15-notification')
    shell.open_menu()
    shell.screenshot('16-list-problem')
    shell.close_menu()

    window.kill()
    window.wait()
    shell.js('T.ext._notifier.clear()')
    shell.setting('remembered-tvs',
                  "{'living': ('Living Room TV', 'desktop'), 'silent': ('Bedroom TV', 'mirror')}")
    shell.setting('protocol', 'airplay')
    subprocess.Popen(driver.preferences('show'))
    shell.wait(lambda: shell.js(
        'global.get_window_actors().some(a => a.meta_window.title === "Screenlob")'), 'preferences')
    time.sleep(1.5)
    shell.screenshot('17-preferences')
    shell.engine.kill()
    shell.kill()


main()
