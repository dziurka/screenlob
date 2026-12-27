// SPDX-License-Identifier: GPL-3.0-only
// Remembers what each TV shows. Used by the menu and by the preferences,
// so it must not import anything from GNOME Shell or GTK.

import GLib from 'gi://GLib';

import {forgetConnection} from './connections.js';

const KEY = 'remembered-tvs';

/**
 * @param {Gio.Settings} settings
 * @returns {{id: string, name: string, mode: string}[]}
 */
export function rememberedTvs(settings) {
    const all = settings.get_value(KEY).deepUnpack();
    return Object.entries(all)
        .map(([id, [name, mode]]) => ({id, name, mode}))
        .sort((a, b) => a.name.localeCompare(b.name));
}

export function rememberedMode(settings, id) {
    return rememberedTvs(settings).find(tv => tv.id === id)?.mode ?? null;
}

export function rememberTv(settings, {id, name}, mode) {
    const all = settings.get_value(KEY).deepUnpack();
    all[id] = [name, mode];
    settings.set_value(KEY, new GLib.Variant('a{s(ss)}', all));
}

export function forgetTv(settings, id) {
    const all = settings.get_value(KEY).deepUnpack();
    delete all[id];
    settings.set_value(KEY, new GLib.Variant('a{s(ss)}', all));
    forgetConnection(settings, id);
}
