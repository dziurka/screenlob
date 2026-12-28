# SPDX-License-Identifier: GPL-3.0-only
"""Install, update, uninstall: also in the middle of a cast, and on a bad computer."""
import os
import signal
import subprocess
import time

import package
from package import CALLED, EXTENSION, HOME, SERVICE, driver, run, wait_state
from tvs import Tv

tv = Tv('Pretend TV')
OTHERS = "['other@example.org', 'another@example.org']"


def files():
    """What is there with our name, apart from what the test itself has made."""
    skip = ('unpacked', 'run', 'screenshots', '.cache', 'shell.log', 'tv.log')
    found = {p.relative_to(HOME) for p in HOME.rglob('*')}
    return {str(p) for p in found if p.parts[0] not in skip and 'screenlob' in str(p).lower()
            and 'dconf' not in str(p) and 'ibus' not in p.parts}


def enabled(shell):
    return shell.gsettings('get', 'org.gnome.shell', 'enabled-extensions')


def test_says_what_is_missing(shell):
    package.unpack()
    # A computer with an older GNOME and without GStreamer.
    poor = HOME / 'unpacked/poor'
    poor.mkdir()
    for name in ('bash', 'id', 'uname', 'grep', 'head', 'ldd', 'sort', 'tr', 'cat',
                 'dirname', 'readlink', 'gdbus', 'gsettings', 'sed', 'fold'):
        (poor / name).symlink_to(f'/usr/bin/{name}')
    (poor / 'gnome-shell').write_text('#!/bin/sh\necho GNOME Shell 48.2\n')
    (poor / 'gnome-shell').chmod(0o755)
    result = run(HOME / 'unpacked/install.sh', env={**os.environ, 'PATH': str(poor)})
    assert result.returncode == 3
    for text in ('Screenlob needs GNOME 50 or 51, and this computer has 48', 'gst-inspect-1.0', 'pw-cli',
                 'sudo eopkg install gstreamer ', ' pipewire', 'Nothing was installed yet'):
        assert text in package.said(result), text
    assert not SERVICE.exists() and not EXTENSION.exists()


def test_install_next_to_others(shell):
    shell.gsettings('set', 'org.gnome.shell', 'enabled-extensions', OTHERS)
    package.install(shell)
    assert enabled(shell) == OTHERS[:-1] + f", '{driver.UUID}']"
    assert oct((package.ENGINE / 'screenlob').stat().st_mode)[-3:] == '755'


def test_full_disk(shell):
    """The old version stays as it was."""
    def installed():
        return {p: p.stat().st_ino for folder in (package.ENGINE, EXTENSION.parent, SERVICE.parent)
                for p in folder.rglob('*')}
    helpers = HOME / 'unpacked/full'
    helpers.mkdir()
    (helpers / 'cp').write_text('#!/bin/sh\n[ "$1" != -R ] || exit 1\nexec /usr/bin/cp "$@"\n')
    (helpers / 'cp').chmod(0o755)
    before = installed()
    result = run(HOME / 'unpacked/install.sh', env={**os.environ, 'PATH': f'{helpers}:{os.environ["PATH"]}'})
    assert result.returncode == 1 and 'nothing was changed' in result.stderr
    assert installed() == before
    assert not list((HOME / '.local/share/gnome-shell').glob('screenlob*'))


def test_receiver(shell):
    """An empty one by default; a package made with one passes it to the engine."""
    assert f"Exec='{package.ENGINE}/screenlob' serve\n" in SERVICE.read_text()
    note = HOME / 'unpacked/RECEIVER'
    assert note.read_text() == '\n'
    package.stop_first_engine(shell)
    note.write_text('0123ABCD\n')
    run(HOME / 'unpacked/install.sh')
    shell.bus.call_sync(
        'org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus',
        'StartServiceByName', driver.GLib.Variant('(su)', (package.NAME, 0)),
        None, 0, 5000, None)
    pid = package.engine_pid(shell)
    environment = open(f'/proc/{pid}/environ').read().split('\0')
    assert 'SCREENLOB_RECEIVER=0123ABCD' in environment
    note.write_text('\n')
    run(HOME / 'unpacked/install.sh')
    # The same build again is no reason for a swap, so nobody has ended the engine.
    os.kill(pid, signal.SIGTERM)
    shell.wait(lambda: not package.engine_runs(shell), 'the engine to end')


def test_clean_environment(shell):
    # As a service would start it: nothing from anybody's shell.
    env = {k: os.environ[k] for k in ('HOME', 'XDG_RUNTIME_DIR', 'DBUS_SESSION_BUS_ADDRESS')}
    engine = subprocess.Popen([package.ENGINE / 'screenlob', 'serve'], env=env,
                              stderr=subprocess.PIPE, text=True)
    shell.wait(lambda: package.engine_runs(shell), 'the engine')
    engine.terminate()
    assert engine.wait(5) == 0
    log = engine.stderr.read()
    assert 'WARN' not in log and 'ERROR' not in log, log


def test_update_while_casting(shell):
    package.connect_by(shell, 'cast')
    time.sleep(0.5)     # the running Shell has to notice
    tv.switch_on()
    shell.open_menu()
    shell.click('Pretend TV')
    shell.click('Copy of the screen')
    wait_state(shell, 'casting')
    old, pid = shell.running_build(), package.engine_pid(shell)
    newer = HOME / 'unpacked/newer'
    package.unpack(newer)
    name = package.relabel(newer, '1.1.0')
    result = run(newer / 'install.sh')
    assert result.returncode == 0 and 'Updated in your home folder' in package.said(result)
    assert 'No need to log out' in package.said(result)
    time.sleep(2)
    assert package.state(shell)['state'] == 'casting' and package.engine_pid(shell) == pid
    assert shell.running_build() == old and shell.banners() is False
    assert (EXTENSION / 'current').read_text() == f'{name}\n{old}\n'

    shell.click('Stop Casting')
    shell.close_menu()
    shell.wait(lambda: shell.running_build() == name, 'the new version', 20)
    assert not os.path.exists(f'/proc/{pid}'), 'the old engine still runs'
    assert shell.banners() is True
    assert enabled(shell).count(driver.UUID) == 1
    assert 'cast-1' in shell.setting('remembered-tvs'), 'an update must not forget'


def test_new_engine_starts_by_itself(shell):
    shell.open_menu()
    shell.see('Remembered: Copy of the screen')   # the tile has the name too
    shell.click('Pretend TV')
    wait_state(shell, 'casting')
    assert shell.banners() is False


def test_uninstall_while_casting(shell):
    result = run(package.ENGINE / 'uninstall.sh')
    assert result.returncode == 0, result.stderr
    assert shell.banners() is True
    assert not package.engine_runs(shell)
    assert enabled(shell) == OTHERS
    assert not files(), files()
    assert 'screenlob' not in subprocess.check_output(['dconf', 'dump', '/'], text=True)


def test_uninstall_after_a_crash(shell):
    # The Shell died during a cast, and Screenlob is removed before it is back.
    shell.kill()
    run(HOME / 'unpacked/install.sh')
    shell.setting('banners-hidden-by-us', 'true')
    shell.banners('false')
    result = run(package.ENGINE / 'uninstall.sh')
    assert 'Switched your notifications back on' in package.said(result)
    assert shell.banners() is True


def test_keep_settings(shell):
    run(HOME / 'unpacked/install.sh')
    shell.setting('position', 'left')
    package.STATE.mkdir(parents=True, exist_ok=True)
    known = package.STATE / 'tvs.json'
    known.write_text('{}')
    result = run(package.ENGINE / 'uninstall.sh', '--keep-settings')
    assert result.returncode == 0 and 'are kept for next time' in package.said(result), result
    assert not EXTENSION.exists() and not SERVICE.exists() and not package.ENGINE.exists()
    assert known.exists()
    run(HOME / 'unpacked/install.sh')
    assert shell.setting('position') == "'left'"
    result = run(package.ENGINE / 'uninstall.sh')
    assert result.returncode == 0 and not package.STATE.exists(), result
    assert 'screenlob' not in subprocess.check_output(['dconf', 'dump', '/'], text=True)


def test_remove_in_the_preferences(shell):
    # Once with systemd's helper, which only this computer's real session has.
    env = {**os.environ, 'PATH': f'{package.pretend_systemd_run()}:{os.environ["PATH"]}'}
    run(HOME / 'unpacked/install.sh')
    shell.start()
    for systemd in (False, True):
        run(HOME / 'unpacked/install.sh')
        assert (package.ENGINE / 'credits.txt').stat().st_size > 10000
        if systemd:
            package.pretend_systemd()
        result = run(*driver.preferences('remove'), env=env, timeout=30)
        assert 'fine' in result.stdout, result.stderr
        assert CALLED.exists() == systemd
        assert not files(), files()
        assert driver.UUID not in enabled(shell)
    assert '--wait' in CALLED.read_text()


def test_log(shell):
    shell.check_log()


try:
    driver.main(globals())
finally:
    tv.switch_off()
