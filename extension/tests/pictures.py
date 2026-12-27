# SPDX-License-Identifier: GPL-3.0-only
"""Takes a picture of every screen. Not a test: look at them yourself.

    LANG=pl_PL.UTF-8 tests/hidden-shell.sh FOLDER python3 tests/pictures.py [light] [large] [preferences]
"""
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

import driver

MOTION = ('set', 'org.gnome.desktop.interface', 'enable-animations')
LIVING = {'device': 'living', 'mode': 'mirror', 'sound': 'tv', 'protocol': 'web',
          'purpose': 'work'}


def watch_for_cut_texts(shell):
    """Every picture also tells which texts of the menu had no room."""
    take = shell.screenshot

    def screenshot(name):
        take(name)
        for text in shell.js('T.cut()') or ():
            print(f'CUT {name}: {text}', flush=True)
    shell.screenshot = screenshot


def menu(shell):
    window = driver.window('Holiday photos')
    shell.js('T.qs.menu.open()')
    shell.screenshot('01-tile-off')
    shell.open_menu()
    shell.screenshot('02-no-engine')
    shell.start_engine()
    shell.hide_tvs('living', 'silent', 'pin', 'flaky', 'dead')
    shell.gsettings(*MOTION, 'true')
    time.sleep(0.5)
    shell.screenshot('03-looking')
    shell.gsettings(*MOTION, 'false')
    shell.screenshot('03-looking-less-motion')
    shell.hide_tvs()
    shell.js('T.ext._caster.engine.startDiscovery()')
    time.sleep(1.2)
    shell.screenshot('03-list')
    page_of = "T.ext._tile.castMenu._go({name: '%s', remember: true, " \
              "tv: T.ext._caster.engine.devices[4]})"
    shell.js(page_of % 'mode')
    shell.screenshot('04-mode')
    shell.js(page_of % 'window')
    shell.screenshot('05-window')
    shell.js('T.ext._tile.castMenu._go(null)')

    shell.gsettings(*MOTION, 'true')
    shell.set_state('connecting', step='waiting_for_picture', **LIVING)
    shell.screenshot('06-connecting')
    shell.gsettings(*MOTION, 'false')
    shell.set_state('needs_pin', **{**LIVING, 'device': 'pin'})
    shell.screenshot('07-pin-empty')
    shell.set_state('needs_pin', reason='wrong_pin', **{**LIVING, 'device': 'pin'})
    shell.js('T.type("12")')
    shell.screenshot('07-pin')
    shell.set_state('casting', **{**LIVING, 'mode': 'desktop'})
    shell.screenshot('08-desktop')
    shell.js("T.ext._tile.castMenu._go({name: 'purpose'})")
    shell.screenshot('08-purpose')
    shell.js("T.ext._tile.castMenu._go({name: 'connection'})")
    shell.screenshot('08-connection')
    shell.js('T.ext._tile.castMenu._go(null)')
    shell.set_state('casting', suggested='airplay', **{**LIVING, 'mode': 'desktop'})
    shell.screenshot('08-suggestion')
    shell.set_state('casting', protocol_wanted='airplay', protocol_failed='airplay',
                    protocol_failed_reason='wrong_pin',
                    **{**LIVING, 'mode': 'desktop', 'purpose': ''})
    shell.screenshot('08-connection-failed')
    shell.set_state('casting', **LIVING)
    shell.setting('show-quality', 'true')
    time.sleep(1.5)     # the running Shell has to notice
    shell.set_quality(fps=58, delay=45)
    shell.screenshot('09-mirror')
    shell.set_quality(fps=4)
    shell.js('T.ext._muter.toggle()')
    shell.set_state('casting', **{**LIVING, 'sound': 'computer'})
    shell.screenshot('10-mirror-other-way')
    shell.set_state('casting', device='silent', mode='window', protocol='airplay')
    shell.screenshot('11-no-sound')
    shell.close_menu()
    shell.js('T.qs.menu.open()')
    shell.screenshot('12-tile-window')
    shell.open_menu()
    shell.gsettings(*MOTION, 'true')
    shell.set_state('reconnecting', deadline=int(time.time()) + 21,
                    **{**LIVING, 'mode': 'desktop'})
    shell.screenshot('13-reconnecting')
    shell.gsettings(*MOTION, 'false')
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


def pretend_installed():
    root = driver.ROOT.parent
    folder = driver.DIR / '.local/lib/screenlob'
    folder.mkdir(parents=True)
    for name in ('LICENSE-moonshine', 'LICENSE-omarchy-airplay', 'LICENSE-dashcast',
                 'LICENSE-openscreen'):
        shutil.copy(root / name, folder)
    credits = Path(os.environ.get('CREDITS', root / 'data/credits.txt'))
    if credits.exists():
        shutil.copy(credits, folder / 'credits.txt')
    (folder / 'ENGINE-VERSION').write_text('0.1.0 (abcdef0)')
    script = folder / 'uninstall.sh'
    script.write_text('#!/bin/sh\n')
    script.chmod(0o755)


def show_preferences(shell, screen, name):
    process = subprocess.Popen(driver.preferences('show', screen),
                               stdout=subprocess.PIPE, text=True)
    cut = json.loads(process.stdout.readline().removeprefix('cut '))
    shell.screenshot(name)
    for text in cut:
        print(f'CUT {name}: {text}', flush=True)
    process.kill()
    process.wait()
    time.sleep(0.3)


def main():
    shell = driver.Shell()
    style = 'prefer-light' if 'light' in sys.argv else 'prefer-dark'
    shell.gsettings('set', 'org.gnome.desktop.interface', 'color-scheme', style)
    if 'large' in sys.argv:
        shell.gsettings('set', 'org.gnome.desktop.interface', 'text-scaling-factor', '1.5')
    shell.start()
    watch_for_cut_texts(shell)
    if 'preferences' not in sys.argv:
        menu(shell)
    else:
        shell.start_engine()
    shell.setting('remembered-tvs',
                  "{'living': ('Living Room TV', 'desktop'), 'silent': ('Bedroom TV', 'mirror')}")
    shell.setting('tv-connections',
                  "{'living': {'choice': <'web'>, 'ways': <['airplay', 'cast', 'web']>},"
                  " 'silent': {'ways': <['airplay']>}}")
    shell.setting('cast-app-id', "'0123ABCD'")
    pretend_installed()
    for number, screen in enumerate(
            ('top', 'bottom', 'tv', 'mode', 'connection', 'about', 'details', 'legal', 'licenses', 'remove'), 17):
        show_preferences(shell, screen, f'{number}-preferences-{screen}')
    shell.engine.kill()
    shell.kill()


main()
