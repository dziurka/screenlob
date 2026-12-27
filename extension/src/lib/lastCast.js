// SPDX-License-Identifier: GPL-3.0-only
// The last cast: how to start it once more, and what is worth knowing when
// something is wrong. Used by the menu and by the preferences, so it must not import
// anything from GNOME Shell or GTK.

import GLib from 'gi://GLib';

const KEY = 'last-cast';

/**
 * @param {Gio.Settings} settings
 * @returns {{id: string, name: string, options: object, about: object}} the TV,
 *     the options for the engine as variants, and texts for details.js
 */
export function lastCast(settings) {
    const {id, name, options, ...about} = settings.get_value(KEY).deepUnpack();
    return {
        id: id?.unpack() ?? '',
        name: name?.unpack() ?? '',
        options: options?.deepUnpack() ?? {},
        about: Object.fromEntries(
            Object.entries(about).map(([key, value]) => [key, value.unpack()])),
    };
}

/** @param {object} [about] - only the texts that are different now */
export function noteLastCast(settings, tv, options, about = {}) {
    const texts = {...lastCast(settings).about, ...about, id: tv.id, name: tv.name};
    settings.set_value(KEY, new GLib.Variant('a{sv}', {
        ...Object.fromEntries(
            Object.entries(texts).map(([key, text]) => [key, new GLib.Variant('s', text)])),
        options: new GLib.Variant('a{sv}', options),
    }));
}
