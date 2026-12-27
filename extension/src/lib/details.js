// SPDX-License-Identifier: GPL-3.0-only
// What helps to find out why a TV does not work, for the clipboard. Used by the
// menu and by the preferences, so it must not import anything from GNOME Shell
// or GTK. Always in English, as it is for whoever reads the report.
//
// Never the name that the TV was given at home, addresses, serial numbers or
// the name of the computer.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import {isPurpose, purposeChoices, wayName} from './connections.js';
import {pathOf, readText} from './installed.js';

const english = text => text;

/** Whether anything was ever cast. */
export const hasDetails = settings => !!lastCast(settings).id;

/**
 * @param {Gio.Settings} settings
 * @param {string} version - of the extension
 * @param {string} gnome - the version of GNOME Shell
 * @returns {Promise<string>} lines about the last cast, also one that failed
 */
export async function tvDetails(settings, version, gnome) {
    const {model, software, choice, used} = lastCast(settings);
    // It is there as "0.1.0 (abc1234)".
    const [, engine] = (await readText(pathOf('ENGINE-VERSION'))).match(/\((\w+)\)/) ?? [];
    const lines = [
        ['Screenlob', `${version} (engine ${engine ?? 'unknown'})`],
        ['TV', model],
        ['TV software', software],
        ['Connection', used ? `${describe(choice)}, used ${wayName(english, used)}` : 'none'],
        ['System', GLib.get_os_info('PRETTY_NAME')],
        ['GNOME', gnome],
        ['Graphics', await graphics()],
    ];
    return lines.map(([name, value]) => `${name}: ${value || 'unknown'}`).join('\n');
}

function describe(choice) {
    if (!isPurpose(choice))
        return 'Manual';
    const [, name] = purposeChoices(english).find(([key]) => key === choice);
    return `Automatic (${name})`;
}

function lastCast(settings) {
    return settings.get_value('last-cast').recursiveUnpack();
}

/** The names of the graphics cards, from the same place as in GNOME Settings. */
function graphics() {
    return new Promise(resolve => Gio.DBus.system.call(
        'net.hadess.SwitcherooControl', '/net/hadess/SwitcherooControl',
        'org.freedesktop.DBus.Properties', 'Get',
        new GLib.Variant('(ss)', ['net.hadess.SwitcherooControl', 'GPUs']),
        new GLib.VariantType('(v)'), Gio.DBusCallFlags.NONE, 2000, null,
        (bus, result) => {
            try {
                const [cards] = bus.call_finish(result).recursiveUnpack();
                resolve(cards.map(card => card.Name).filter(name => name).join(', '));
            } catch {
                resolve('');
            }
        }));
}
