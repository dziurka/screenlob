# SPDX-License-Identifier: GPL-3.0-only
"""The preferences: GNOME opens them, and every widget changes its setting."""
import subprocess

import driver

TVS = "{'living': ('Living Room TV', 'desktop'), 'silent': ('Bedroom TV', 'mirror')}"

CONNECTIONS = ("{'living': {'choice': <'cast'>, 'ways': <['airplay', 'cast', 'web']>},"
               " 'silent': {'ways': <['airplay']>}}")


def test_open_from_the_menu(shell):
    shell.start_engine()
    shell.open_menu()
    shell.see('Garage TV')
    shell.click('Casting Settings')
    shell.wait(lambda: shell.js(
        'global.get_window_actors().some(a => a.meta_window.title === "Screenlob")'),
        'the window')
    assert shell.menu() == []


def test_widgets(shell):
    shell.setting('remembered-tvs', TVS)
    shell.setting('tv-connections', CONNECTIONS)
    shell.setting('last-cast', "{'id': <'living'>, 'name': <'Living Room TV'>, 'used': <'airplay'>,"
                  " 'choice': <'airplay'>, 'model': <'Example QE55'>, 'software': <'1.2.3'>}")
    result = subprocess.run(driver.preferences(),
                            text=True, capture_output=True, timeout=20)
    assert 'fine' in result.stdout, result.stderr
    noise = ('keyfile', 'gtk_window_present')
    errors = [line for line in result.stderr.splitlines()
              if line.strip() and not any(text in line for text in noise)]
    assert not errors, '\n'.join(errors)


def test_copy_details(shell):
    # Only a key or a click from a user may change the clipboard.
    window = subprocess.Popen(driver.preferences('show', 'copy'),
                              text=True, stdout=subprocess.PIPE)
    window.stdout.readline()
    shell.js('T.press_key("Return")')
    shell.wait(lambda: 'TV: ' in shell.clipboard(), 'the details')
    window.kill()
    window.wait()
    assert shell.clipboard().splitlines()[1:4] == [
        'TV: Example QE55', 'TV software: 1.2.3', 'Connection: Manual, used AirPlay']


def test_log(shell):
    complaints = shell.complaints()
    assert not complaints, '\n'.join(complaints)


driver.main(globals())
