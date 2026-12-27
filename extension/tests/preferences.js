// SPDX-License-Identifier: GPL-3.0-only
// Opens the real preferences outside GNOME's own dialog, so that a test can
// reach every widget. Started by test_preferences.py in the hidden Shell.

import Adw from 'gi://Adw?version=1';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Gtk from 'gi://Gtk?version=4.0';

const SERVICE = '/usr/share/gnome-shell/org.gnome.Shell.Extensions.src.gresource';
const UUID = 'screenlob@dziurka.github.io';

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

const [name] = new TextDecoder().decode(dir.get_child('current').load_contents(null)[1]).split('\n');
const source = Gio.SettingsSchemaSource.new_from_directory(
    dir.resolve_relative_path(`v/${name}/schemas`).get_path(),
    Gio.SettingsSchemaSource.get_default(), false);
const settings = new Gio.Settings({
    settings_schema: source.lookup(metadata['settings-schema'], false),
});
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
    const inside = (tv, title) => [...walk(row(tv))].find(w =>
        w instanceof Adw.ComboRow && w.title === title && w.visible);
    const saved = () => settings.get_value('remembered-tvs').recursiveUnpack();
    inside('Bedroom TV', 'What to show?').selected = 0;
    same(saved().silent, ['Bedroom TV', 'desktop'], 'changed mode');
    inside('Bedroom TV', 'What to show?').selected = 3;
    same(saved().silent[1], 'ask', 'ask');
    same(row('Bedroom TV').subtitle, 'Ask every time', 'subtitle with one way');

    // What it is used for: only where there is a choice.
    const question = 'What are you casting?';
    same(inside('Bedroom TV', question), undefined, 'the choice of a TV with one way');
    const connection = inside('Living Room TV', question);
    const names = [...Array(connection.model.get_n_items()).keys()]
        .map(n => connection.model.get_string(n));
    same(names, ['Work', 'Film', 'Manual: TV web browser', 'Manual: AirPlay',
        'Manual: Google Cast'], 'choices');
    same(connection.selected, 4, 'what the menu has remembered');
    same(row('Living Room TV').subtitle, 'Extra desktop · Manual: Google Cast', 'subtitle');
    const choice = () => settings.get_value('tv-connections').recursiveUnpack().living?.choice;
    for (const [index, value] of [[1, 'film'], [2, 'web'], [3, 'airplay'], [0, 'work']]) {
        connection.selected = index;
        same(choice(), value, 'choice');
    }
    const connections = settings.get_value('tv-connections').recursiveUnpack();
    settings.set_value('tv-connections', new GLib.Variant('a{sa{sv}}', {living: {
        choice: new GLib.Variant('s', 'film'),
        ways: new GLib.Variant('as', connections.living.ways),
    }}));
    await pause(100);
    same(connection.selected, 1, 'a choice made in the menu while the window is open');

    const all = settings.get_value('remembered-tvs').recursiveUnpack();
    settings.set_value('remembered-tvs',
        new GLib.Variant('a{s(ss)}', {...all, new: ['Attic TV', 'mirror']}));
    await pause(100);
    same(inside('Attic TV', 'What to show?')?.selected, 1, 'a TV remembered while the window is open');
    for (const name of ['Attic TV', 'Bedroom TV', 'Living Room TV']) {
        [...walk(row(name))].find(w => w.tooltip_text === 'Forget This TV').emit('clicked');
        await pause(50);
        same(row(name).visible, false, `${name} forgotten`);
    }
    same(row('None yet').visible, true, 'the empty list');
    same(settings.get_value('tv-connections').recursiveUnpack(), {}, 'forgotten choices');

    // Position.
    for (const [label, value] of
        [['Left', 'left'], ['Right', 'right'], ['Below', 'below'], ['Above', 'above']]) {
        find(w => w instanceof Gtk.ToggleButton && w.label === label).active = true;
        same(settings.get_string('position'), value, 'position');
    }

    same(row('Scale').selected, 0, 'the scale at first');
    for (const [index, value] of [[1, 1], [2, 1.25], [3, 1.5], [4, 2], [0, 0]]) {
        row('Scale').selected = index;
        same(settings.get_double('scale'), value, 'scale');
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
    // The app on the TV: only a real ID is kept.
    const id = row('Cast app ID, empty for the built-in one');
    const wrong = row('That is not an app ID. It has eight characters: digits and the letters A to F.');
    for (const [typed, kept, refused] of [
        ['0123abcd', '0123ABCD', false], ['0123', '0123ABCD', true],
        ['0123ABCG', '0123ABCD', true], [' 89abcdef ', '89ABCDEF', false], ['', '', false]]) {
        id.text = typed;
        same(wrong.visible, false, 'no complaints while typing');
        id.emit('apply');
        same(settings.get_string('cast-app-id'), kept, `ID after "${typed}"`);
        same(wrong.visible, refused, `complaint about "${typed}"`);
        if (!refused)
            same(id.text, kept, 'the ID as it is kept');
    }
    same(settings.get_boolean('use-dashcast'), false, 'DashCast is off at first');
    row('Use DashCast').active = true;
    same(settings.get_boolean('use-dashcast'), true, 'DashCast');
    same(id.sensitive, false, 'the ID with DashCast on');
    row('Use DashCast').active = false;
    same(id.sensitive, true, 'the ID with DashCast off');

    row('Check for updates once a day').active = false;
    same(settings.get_boolean('check-for-updates'), false, 'updates');

    same(settings.get_boolean('show-quality'), false, 'quality is off at first');
    row('Show the delay and frame rate').active = true;
    same(settings.get_boolean('show-quality'), true, 'quality');
    row('Resolution').selected = 2;
    same(settings.get_string('resolution'), '1280x720', 'resolution');
    row('Bitrate').selected = 1;
    same(settings.get_uint('bitrate'), 6000, 'bitrate');
    row('Bitrate').selected = 0;
    same(settings.get_uint('bitrate'), 0, 'bitrate');
}

const buttonOf = widget => [...walk(widget)].find(w => w instanceof Gtk.Button);
/** About, the licenses, removal: the last three rows. */
const at = index => [...walk()].filter(w => w instanceof Adw.ActionRow).slice(-3)[index];
async function aboutPage(index) {
    at(0).activate();
    await pause(500);
    [...walk(window.get_visible_dialog())]
        .filter(w => w instanceof Adw.PreferencesRow && w.get_mapped()).at(index).emit('activate');
}
const scrollDown = () => {
    const {vadjustment} = find(w => w instanceof Gtk.ScrolledWindow && w.get_mapped());
    vadjustment.value = vadjustment.upper;
};

/** Texts on the screen that end in "…" because there was no room. */
const cut = () => [...walk()]
    .filter(w => w instanceof Gtk.Label && w.get_mapped() && w.get_layout().is_ellipsized())
    .map(w => w.label);

const tvRow = () => [...walk()].filter(w => w instanceof Adw.ExpanderRow)
    .find(w => [...walk(w)].filter(child => child instanceof Adw.ComboRow).length === 2);
async function openList(index) {
    await SCREENS.tv();
    [...walk(tvRow())].filter(w => w instanceof Adw.ComboRow)[index].activate();
}

// By position, so that they work in every language.
const SCREENS = {
    top: () => {},
    bottom: scrollDown,
    tv: async () => {
        const tv = tvRow();
        tv.expanded = true;
        await pause(400);
    },
    mode: () => openList(0),
    connection: () => openList(1),
    copy: () => row('Copy TV Details').grab_focus(),
    about: () => at(0).activate(),
    details: () => aboutPage(0),
    legal: () => aboutPage(-1),
    licenses: () => at(1).activate(),
    remove: () => buttonOf(at(2)).emit('clicked'),
};

async function show(screen) {
    scrollDown();
    if (['top', 'tv', 'mode', 'connection'].includes(screen))
        find(w => w instanceof Gtk.ScrolledWindow).vadjustment.value = 0;
    await pause(300);
    await SCREENS[screen]();
    await pause(700);
    print(`cut ${JSON.stringify(cut())}`);
}

/** Says yes, as the user would, and waits for the answer. */
async function remove() {
    await show('remove');
    const dialog = () => window.get_visible_dialog();
    same(dialog().heading, 'Remove Screenlob?', 'question');
    [...walk(dialog())].find(w => w instanceof Gtk.Button && w.label === 'Remove')
        .emit('clicked');
    for (let i = 0; i < 100 && dialog()?.heading !== 'Screenlob Is Removed'; i++)
        await pause(100);
    same(dialog()?.heading, 'Screenlob Is Removed', 'answer');
}

async function main() {
    // Give the engine a moment to tell about its TVs.
    await pause(500);
    [...walk()].filter(w => w instanceof Adw.ExpanderRow).at(-1).expanded = true;
    if (ARGV[0] === 'show') {
        await show(ARGV[1]).catch(e => {
            printerr(e.message, e.stack);
            print('cut ["the test itself failed"]');
        });
        return;
    }
    try {
        await (ARGV[0] === 'remove' ? remove() : test());
        print('fine');
    } catch (e) {
        printerr(e.message, e.stack);
    }
    window.close();
    loop.quit();
}

main();
await loop.runAsync();
