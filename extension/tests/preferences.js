// SPDX-License-Identifier: GPL-3.0-or-later
// Opens the real preferences outside GNOME's own dialog, so that a test can
// reach every widget. Started by test_preferences.py in the hidden Shell.

import Adw from 'gi://Adw?version=1';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Gtk from 'gi://Gtk?version=4.0';

const SERVICE = '/usr/share/gnome-shell/org.gnome.Shell.Extensions.src.gresource';
const UUID = 'screenlob@screenlob.org';

Gio.Resource.load(SERVICE)._register();
Adw.init();
// GNOME's own dialog adds this too.
String.prototype.format = imports.format.format;
const {extensionManager} = await import(
    'resource:///org/gnome/Shell/Extensions/js/extensionsService.js');

const dir = Gio.File.new_for_path(
    `${GLib.get_user_data_dir()}/gnome-shell/extensions/${UUID}`);
const [, bytes] = dir.get_child('metadata.json').load_contents(null);
const metadata = JSON.parse(new TextDecoder().decode(bytes));
const extension = {stateObj: null};
extensionManager.lookup = uuid => uuid === UUID ? extension : undefined;

const {default: Preferences} = await import(dir.get_child('prefs.js').get_uri());
const prefs = new Preferences({...metadata, dir, path: dir.get_path()});
extension.stateObj = prefs;

const window = new Adw.PreferencesWindow({
    title: 'Screenlob', search_enabled: false, default_width: 680, default_height: 860,
});
await prefs.fillPreferencesWindow(window);
window.present();

const settings = prefs.getSettings();
const loop = new GLib.MainLoop(null, false);
const pause = ms => new Promise(resolve => GLib.timeout_add(GLib.PRIORITY_DEFAULT, ms, () => {
    resolve();
    return GLib.SOURCE_REMOVE;
}));

function* walk(widget = window) {
    yield widget;
    for (let child = widget.get_first_child(); child; child = child.get_next_sibling())
        yield* walk(child);
}
const find = check => [...walk()].find(check);
const row = title => find(w => w instanceof Adw.PreferencesRow && w.title === title);
const iconOf = title => [...walk(row(title))].find(w => w instanceof Gtk.Image).icon_name;

function same(actual, wanted, what) {
    if (JSON.stringify(actual) !== JSON.stringify(wanted))
        throw new Error(`${what}: ${JSON.stringify(actual)}, not ${JSON.stringify(wanted)}`);
}

async function test() {
    // Remembered TVs: change, live update from the menu, forget.
    row('Bedroom TV').selected = 0;
    same(settings.get_value('remembered-tvs').recursiveUnpack().silent,
        ['Bedroom TV', 'desktop'], 'changed mode');
    row('Bedroom TV').selected = 3;
    same(settings.get_value('remembered-tvs').recursiveUnpack().silent[1], 'ask', 'ask');
    const all = settings.get_value('remembered-tvs').recursiveUnpack();
    settings.set_value('remembered-tvs',
        new GLib.Variant('a{s(ss)}', {...all, new: ['Attic TV', 'mirror']}));
    await pause(100);
    same(row('Attic TV')?.selected, 1, 'a TV remembered while the window is open');
    for (const name of ['Attic TV', 'Bedroom TV', 'Living Room TV']) {
        [...walk(row(name))].find(w => w.tooltip_text === 'Forget This TV').emit('clicked');
        await pause(50);
        same(row(name).visible, false, `${name} forgotten`);
    }
    same(row('None yet').visible, true, 'the empty list');

    // Position.
    for (const [label, value] of
        [['Left', 'left'], ['Right', 'right'], ['Below', 'below'], ['Above', 'above']]) {
        find(w => w instanceof Gtk.ToggleButton && w.label === label).active = true;
        same(settings.get_string('position'), value, 'position');
    }

    // Icons follow the settings.
    same(iconOf('Play sound on'), 'audio-speakers-symbolic', 'icon');
    row('Play sound on').selected = 1;
    same(settings.get_string('sound'), 'computer', 'sound');
    same(iconOf('Play sound on'), 'screenlob-sound-computer-symbolic', 'icon');
    const mute = 'Mute notifications during a copy of the screen';
    same(iconOf(mute), 'notifications-disabled-symbolic', 'icon');
    row(mute).active = false;
    same(settings.get_boolean('mute-notifications'), false, 'mute');
    same(iconOf(mute), 'preferences-system-notifications-symbolic', 'icon');

    // Advanced.
    const texts = [];
    for (const [index, value] of ['', 'web', 'airplay', 'cast'].entries()) {
        row('Connection').selected = index;
        same(settings.get_string('protocol'), value, 'protocol');
        texts.push(row('Connection').subtitle);
    }
    same(texts, [
        'Automatic aims for the smallest delay',
        'From the next cast on, if the TV supports it',
        'Picture only, no sound: Bedroom TV (no sound)',
        'From the next cast on, if the TV supports it',
    ], 'connection');
    row('Resolution').selected = 2;
    same(settings.get_string('resolution'), '1280x720', 'resolution');
    row('Bitrate').selected = 1;
    same(settings.get_uint('bitrate'), 6000, 'bitrate');
    row('Bitrate').selected = 0;
    same(settings.get_uint('bitrate'), 0, 'bitrate');
}

async function main() {
    // Give the engine a moment to tell about its TVs.
    await pause(500);
    find(w => w instanceof Adw.ExpanderRow).expanded = true;
    if (ARGV[0] === 'show')
        return;
    try {
        await test();
        print('fine');
    } catch (e) {
        printerr(e.message, e.stack);
    }
    window.close();
    loop.quit();
}

main();
await loop.runAsync();
