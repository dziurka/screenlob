# SPDX-License-Identifier: GPL-3.0-only
"""Starts the hidden Shell and the fake engine, and clicks like a user would."""
import itertools
import json
import os
import re
import shutil
import subprocess
import sys
import time
import traceback
from pathlib import Path

from gi.repository import Gio, GLib

ROOT = Path(__file__).resolve().parent.parent
DIR = Path(os.environ['TEST_DIR'])
UUID = 'screenlob@dziurka.github.io'
SCHEMA = 'org.gnome.shell.extensions.screenlob'
EXTENSION = DIR / '.local/share/gnome-shell/extensions' / UUID

# A cast to the first TV of the fake engine.
LIVING = {'device': 'living', 'mode': 'desktop', 'sound': 'tv', 'protocol': 'web'}

numbers = itertools.count(1)

# The hidden Shell has an empty system bus, and says so. The last one is from the
# extension for tray icons that some systems come with.
NOT_OURS = ('Could not get a proxy for user', 'Using Wayland display name',
            "Looking for StatusNotifierItem's")

# Helpers that live inside the hidden Shell.
HELPERS = '''(async () => {
const {default: Clutter} = await import('gi://Clutter');
const pointer = global.stage.context.get_backend().get_default_seat()
    .create_virtual_device(Clutter.InputDeviceType.POINTER_DEVICE);
const keyboard = global.stage.context.get_backend().get_default_seat()
    .create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE);
const walk = (actor, out = []) => {
    if (!actor.mapped) return out;
    out.push(actor);
    actor.get_children().forEach(child => walk(child, out));
    return out;
};
globalThis.T = {
    get qs() { return Main.panel.statusArea.quickSettings; },
    get loader() { return Main.extensionManager.lookup('%s').stateObj; },
    // Before 0.5.0 there was no loader.
    get ext() { return '_running' in T.loader ? T.loader._running?.build : T.loader; },
    texts(root) {
        return walk(root).map(a => a.constructor.name === 'St_Button' ? a.label
            : a.constructor.name.includes('Label') ? a.text : '').filter(text => text);
    },
    cut(root = T.ext._tile.menu.actor) {
        return walk(root).filter(a => a.clutter_text?.get_layout().is_ellipsized())
            .map(a => a.text);
    },
    menu() { return T.ext._tile.menu.isOpen ? T.texts(T.ext._tile.menu.actor) : []; },
    find(text, root = global.stage) {
        return walk(root).find(a => a !== global.stage &&
            ([a.text, a.accessible_name].includes(text) ||
             a.constructor.name === 'St_Button' && a.label === text));
    },
    point(text) {
        const actor = T.find(text, T.ext._tile.menu.actor) ??
            T.find(text, T.qs.menu.actor) ?? T.find(text);
        if (!actor) return false;
        const [x, y] = actor.get_transformed_position();
        const [w, h] = actor.get_transformed_size();
        // Twice, as the very first one leaves the pointer at the top.
        for (let i = 0; i < 2; i++)
            pointer.notify_absolute_motion(GLib.get_monotonic_time(), x + w / 2, y + h / 2);
        return true;
    },
    press() {
        for (const state of [Clutter.ButtonState.PRESSED, Clutter.ButtonState.RELEASED])
            pointer.notify_button(GLib.get_monotonic_time(), 1, state);
        return true;
    },
    type(text) {
        for (const c of text) T.key(Clutter[`KEY_${c}`]);
        return true;
    },
    key(symbol) {
        for (const state of [Clutter.KeyState.PRESSED, Clutter.KeyState.RELEASED])
            keyboard.notify_keyval(GLib.get_monotonic_time(), symbol, state);
        return true;
    },
    wiggle(x) {
        pointer.notify_absolute_motion(GLib.get_monotonic_time(), 100 + x * 10, 500);
        return true;
    },
    press_key(name) { return T.key(Clutter[`KEY_${name}`]); },
    get _ours() {
        return Main.messageTray.getSources().filter(s => s.title === 'Screenlob')
            .flatMap(s => s.notifications);
    },
    notifications() { return T._ours.map(n => n.body); },
    notices() { return T._ours.map(n => [n.title, n.body ?? '', n.actions.map(a => a.label)]); },
    press_action(label) {
        const action = T._ours.flatMap(n => n.actions).find(a => a.label === label);
        action?.activate();
        return !!action;
    },
    indicator() {
        const i = T.ext._indicator;
        return i.visible ? [i._icon.gicon.file.get_basename(), i._label.text] : null;
    },
    // null when there is no spinner to see, else whether it turns.
    turning() {
        const loader = walk(T.ext._tile.menu.actor)
            .find(a => a.constructor.name.includes('ScreenlobLoader'));
        return loader ? !!loader._spinner._playing : null;
    },
    tile() {
        const t = T.ext._tile;
        return [t.gicon.file.get_basename(), t.subtitle, t.checked];
    },
};
return true;
})()''' % UUID


def build(name=None):
    """The folder of a build, or of the one that runs or will run."""
    notes = [EXTENSION / note for note in ('running', 'current') if (EXTENSION / note).exists()]
    if not notes:       # before 0.5.0
        return EXTENSION
    return EXTENSION / 'v' / (name or notes[0].read_text().split()[0])


def add_build(version, change=lambda folder: None):
    """Copies the installed build under another version, as if it was new."""
    name = f'{version}-{next(numbers):08x}'
    folder = EXTENSION / 'v' / name
    shutil.copytree(build(), folder)
    metadata = json.loads((folder / 'metadata.json').read_text())
    (folder / 'metadata.json').write_text(json.dumps({**metadata, 'version-name': version}))
    change(folder)
    return name


def change(file, old, new):
    """For add_build()."""
    def work(folder):
        text = (folder / file).read_text()
        assert old in text
        (folder / file).write_text(text.replace(old, new))
    return work


def choose_build(*names):
    """What install.sh does last."""
    new = EXTENSION / 'current.new'
    new.write_text(''.join(f'{name}\n' for name in names))
    new.rename(EXTENSION / 'current')


class Shell:
    def __init__(self):
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION)
        self.log_path = DIR / 'shell.log'
        self.engine = None
        self.process = None

    def launch(self):
        """Starts the Shell, whatever becomes of the extension."""
        self.process = subprocess.Popen(
            ['gnome-shell', '--headless', '--unsafe-mode', '--wayland-display',
             'screenlob-test', '--virtual-monitor', '1280x900'],
            stdout=self.log_path.open('a'), stderr=subprocess.STDOUT)
        self.wait(lambda: self._is_true('Main.layoutManager._startingUp === false'),
                  'the Shell to start', 30)

    def start(self):
        self.launch()
        self.wait(self.is_up, 'the extension', 30)
        self.js(HELPERS)
        # What the user's own processes would inherit when they are started on demand.
        self.bus.call_sync(
            'org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus',
            'UpdateActivationEnvironment',
            GLib.Variant('(a{ss})', ({'WAYLAND_DISPLAY': 'screenlob-test'},)), None, 0, 5000, None)
        self.js('Main.overview.hide()')
        time.sleep(0.5)

    def is_up(self):
        return self._is_true(f'Main.extensionManager.lookup("{UUID}")?.state === 1')

    def _is_true(self, code):
        """Also while the Shell cannot answer yet."""
        try:
            return self.js(code)
        except GLib.Error:
            return False

    def kill(self):
        self.process.kill()
        self.process.wait()

    def login(self):
        self.kill()
        self.start()

    def takes_over(self, name, seconds=8):
        """Waits until this build runs and the installer can know."""
        self.wait(lambda: self.running_build() == name and self.js('!!T.ext._opened'), name, seconds)
        self.wait(lambda: (EXTENSION / 'running').read_text() == f'{name}\n', 'the note')

    def off_and_on(self):
        """In one go, as GNOME does when another extension is switched off."""
        self.js('(() => { T.loader.disable(); T.loader.enable(); return true; })()')

    def running(self):
        return self.bus.call_sync(
            'org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus',
            'NameHasOwner', GLib.Variant('(s)', ('org.gnome.Shell',)),
            None, 0, 5000, None).unpack()[0]

    def js(self, code):
        ok, result = self.bus.call_sync(
            'org.gnome.Shell', '/org/gnome/Shell', 'org.gnome.Shell', 'Eval',
            GLib.Variant('(s)', (code,)), None, 0, 20000, None).unpack()
        if not ok:
            raise RuntimeError(f'{code}\n  {result}')
        return json.loads(result) if result else None

    def wait(self, check, what, seconds=8):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if check():
                return
            time.sleep(0.1)
        raise AssertionError(f'waited in vain for {what}\n  menu: {self.menu()}')

    def menu(self):
        try:
            return self.js('T.menu()')
        except (GLib.Error, RuntimeError):
            return '?'

    def see(self, text, seconds=8):
        self.wait(lambda: any(text in line for line in self.menu()), repr(text), seconds)

    def click(self, text):
        self.wait(lambda: self.js(f'!!T.find({json.dumps(text)})'), f'{text!r} to click')
        time.sleep(0.25)
        assert self.js(f'T.point({json.dumps(text)})'), text
        time.sleep(0.1)  # the Shell has to notice where the pointer is
        self.js('T.press()')
        time.sleep(0.25)

    def stop_casting(self):
        self.click('Stop Casting')
        # The casting screen has the name of the TV too, so do not click it there.
        self.see('Choose a TV')

    def casting(self):
        self.wait(lambda: self.js('T.ext._caster.state.state') == 'casting', 'the picture')

    def running_build(self):
        """Its name, and nothing before 0.5.0."""
        return self.js('T.loader._running?.name ?? null')

    def monitors(self):
        return self.js('Main.layoutManager.monitors.length')

    def notices(self):
        """Our notifications: title, text and buttons of each."""
        return self.js('T.notices()')

    def connection(self, tv):
        """What is remembered about reaching a TV, as JSON."""
        return self.js("JSON.stringify(T.ext._caster._settings.get_value('tv-connections')"
                       f".recursiveUnpack()['{tv}'])")

    def clipboard(self):
        return self.js('''new Promise(resolve => global.stage.context.get_backend() &&
            imports.gi.St.Clipboard.get_default().get_text(
                imports.gi.St.ClipboardType.CLIPBOARD, (_c, text) => resolve(text ?? '')))''')

    def pick(self, now, way):
        """Chooses a connection by hand."""
        self.click(now)
        self.click('Manual')
        self.click(way)

    def open_menu(self):
        # In two steps, as by hand: GNOME warns when a tile has no place yet.
        self.js('T.qs.menu.open()')
        time.sleep(0.2)
        self.js('T.ext._tile.menu.open()')
        time.sleep(0.4)

    def close_menu(self):
        self.js('T.qs.menu.close()')
        time.sleep(0.4)

    def screenshot(self, name):
        time.sleep(0.4)
        folder = DIR / 'screenshots'
        folder.mkdir(exist_ok=True)
        self.bus.call_sync(
            'org.gnome.Shell.Screenshot', '/org/gnome/Shell/Screenshot',
            'org.gnome.Shell.Screenshot', 'Screenshot',
            GLib.Variant('(bbs)', (False, False, str(folder / f'{name}.png'))),
            None, 0, 10000, None)

    # The fake engine

    def start_engine(self, *options):
        self.calls_path = DIR / 'engine.log'
        self.engine = subprocess.Popen(
            [sys.executable, '-W', 'ignore', ROOT / 'tools/fake-engine.py', *options],
            stdout=self.calls_path.open('w'))
        self.wait(lambda: 'ready' in self.calls_path.read_text(), 'the engine')

    def stop_engine(self):
        self.engine.kill()
        self.engine.wait()
        time.sleep(0.3)

    def calls(self, method):
        lines = map(json.loads, self.calls_path.read_text().splitlines())
        return [c[1:] for c in lines if isinstance(c, list) and c[0] == method]

    def start_options(self):
        return self.calls('Start')[-1][1]

    def fake(self, method, args=None):
        self.bus.call_sync('io.github.dziurka.Screenlob.Engine1', '/io/github/dziurka/Screenlob/Engine1',
                           'io.github.dziurka.Screenlob.Fake1', method, args, None, 0, 5000, None)
        time.sleep(0.3)

    def set_state(self, state, **extra):
        kind = {str: 's', int: 'x'}
        self.fake('SetState', GLib.Variant('(a{sv})', ({
            k: GLib.Variant(kind[type(v)], v)
            for k, v in {'state': state, **extra}.items()},)))

    def set_quality(self, **numbers):
        self.fake('SetQuality', GLib.Variant('(a{sv})', ({
            k: GLib.Variant('u', v) for k, v in numbers.items()},)))

    def hide_tvs(self, *ids):
        self.fake('SetHidden', GLib.Variant('(as)', (ids,)))

    # Settings

    def gsettings(self, *args):
        result = subprocess.run(['gsettings', *args], check=True, text=True,
                                capture_output=True).stdout.strip()
        if 'set' in args:
            at = args.index('set')
            self.wait(lambda: self._noticed(args[:at], *args[at + 1:at + 3]),
                      f'the Shell to notice {args[at + 2]}')
        return result

    def _noticed(self, where, schema, key):
        """A busy Shell hears late of a change from outside, and of two quick ones only once.

        Asked anew each time, as the Shell may change the setting right away."""
        saved = self.gsettings(*where, 'get', schema, key)
        if not self.running():
            return True
        there = self.js(f"""(() => {{
            const settings = '{schema}' === '{SCHEMA}'
                ? T.ext?._settings : new imports.gi.Gio.Settings({{schema_id: '{schema}'}});
            return settings?.settings_schema.has_key('{key}')
                ? settings.get_value('{key}').print(true) : null;
        }})()""")
        return there is None or there == saved

    def setting(self, key, value=None):
        where = ['--schemadir', str(build() / 'schemas')]
        if value is None:
            return self.gsettings(*where, 'get', SCHEMA, key)
        return self.gsettings(*where, 'set', SCHEMA, key, value)

    def banners(self, value=None):
        where = ['org.gnome.desktop.notifications', 'show-banners']
        if value is None:
            return self.gsettings('get', *where) == 'true'
        self.gsettings('set', *where, value)
        time.sleep(0.2)

    def extension(self, action):
        subprocess.run(['gnome-extensions', action, UUID], check=True)
        time.sleep(0.6)

    def check_log(self, *expected):
        """There must be nothing about us in it, nor script errors of any kind."""
        bad = re.compile(r'screenlob|JS ERROR|CRITICAL|already disposed|'
                         r'St-WARNING|Clutter-WARNING', re.I)
        found, skipping = [], False
        for line in self.log_path.read_text().splitlines():
            # Where an error came from belongs to the line before.
            if not re.search(r'^\s*\S*@(file|resource):', line):
                skipping = (skipping and line in (
                    '', 'Stack trace:', '  ### Promise created here: ###') or
                            any(text in line for text in (*NOT_OURS, *expected)))
            # The folder of the test may have our name too.
            if not skipping and bad.search(line.replace(str(DIR), '')):
                found.append(line)
        assert not found, '\n'.join(found)


def preferences(*args):
    """The command that opens the preferences on their own."""
    lib = '/usr/lib64/gnome-shell'
    return ['env', f'GI_TYPELIB_PATH={lib}/girepository-1.0', f'LD_LIBRARY_PATH={lib}',
            'gjs', '-m', str(ROOT / 'tests/preferences.js'), *args]


def window(title):
    """Opens a real window in the hidden Shell."""
    code = (f"import gi; gi.require_version('Gtk', '4.0')\n"
            f"from gi.repository import Gtk, GLib\n"
            f"Gtk.init(); w = Gtk.Window(title={title!r}, default_width=300)\n"
            f"w.present(); GLib.MainLoop().run()")
    return subprocess.Popen([sys.executable, '-c', code])


def main(tests):
    """Runs functions that take a Shell, in order, and ends the program."""
    shell = Shell()
    failed = 0
    try:
        if 'BARE' not in os.environ:
            shell.start()
        for name, test in list(tests.items()):
            if not name.startswith('test_'):
                continue
            try:
                test(shell)
                print(f'ok    {name[5:]}  {time.strftime("%T")}', flush=True)
            except Exception as error:
                failed += 1
                print(f'FAIL  {name[5:]}: {error!r}', flush=True)
                traceback.print_exc()
                if shell.process:
                    shell.screenshot(f'failed-{name}')
                break
    finally:
        if shell.engine:
            shell.engine.kill()
        if shell.process:
            shell.kill()
    sys.exit(1 if failed else 0)
