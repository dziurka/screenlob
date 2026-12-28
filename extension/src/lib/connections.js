// SPDX-License-Identifier: GPL-3.0-only
// What the user casts for, and the ways to reach a TV. Used by the menu and by
// the preferences, so it must not import anything from GNOME Shell or GTK; each
// brings its own gettext.
//
// A choice is either a purpose, and then the engine picks the way, or a way
// itself under the engine's name for it: web, airplay or cast.

import GLib from 'gi://GLib';

import {Purpose} from './constants.js';

const KEY = 'tv-connections';
/** What 0.3 had instead: one way for all TVs. */
const OLD_KEY = 'protocol';

export const isPurpose = choice => Object.values(Purpose).includes(choice);

/**
 * @param {Function} _ - gettext
 * @returns {string[][]} purpose, its name, and what it is good at
 */
export function purposeChoices(_) {
    return [
        // Translators: What the TV is used for: work at the computer. A noun, next to “Film”
        [Purpose.WORK, _('Work'), _('Fastest response to mouse and keyboard')],
        // Translators: What the TV is used for: watching films or videos. A noun, next to “Work”
        [Purpose.FILM, _('Film'), _('Smooth picture for watching')],
    ];
}

/**
 * @param {Function} _ - gettext
 * @returns {string[][]} way, its name, and what it is good at
 */
export function wayChoices(_) {
    return [
        // Translators: One of the ways to send the picture: through the web browser that is built into the TV
        ['web', _('TV web browser'), _('Fastest response')],
        ['airplay', 'AirPlay', _('Smooth picture')],
        ['cast', 'Google Cast', _('Works with most TVs')],
    ];
}

/** @param {string} way - the engine's name for it, or empty */
export function wayName(_, way) {
    if (!way)
        return '';
    const [, name] = wayChoices(_).find(([key]) => key === way) ?? [];
    return name ?? way;
}

export function choiceName(_, choice) {
    const [, name] = purposeChoices(_).find(([key]) => key === choice) ?? [];
    // Translators: The user chose the connection. %s is its name, such as “AirPlay”
    return name ?? _('Manual: %s').format(wayName(_, choice));
}

/**
 * @param {Gio.Settings} settings
 * @param {string} id - the TV
 * @returns {{choice: string, prefer: object, ways: string[]}} what was chosen
 *     last, the way that was kept for a purpose, and the ways the TV
 *     had when it was last seen
 */
export function connectionOf(settings, id) {
    return complete(settings.get_value(KEY).recursiveUnpack()[id]);
}

const complete = saved => ({
    choice: saved?.choice || Purpose.WORK,
    prefer: saved?.prefer ?? {},
    ways: saved?.ways ?? [],
});

/** @param {object} changes - only the fields that are different now */
export function noteConnection(settings, id, changes) {
    const all = settings.get_value(KEY).recursiveUnpack();
    all[id] = {...connectionOf(settings, id), ...changes};
    write(settings, all);
}

/**
 * Remembers what the user has chosen. A way chosen by hand also ends the
 * preference for any other one, or a purpose would bring that one back.
 */
export function noteChoice(settings, id, choice) {
    const {prefer} = connectionOf(settings, id);
    const kept = Object.entries(prefer).filter(([, way]) => isPurpose(choice) || way === choice);
    noteConnection(settings, id, {choice, prefer: Object.fromEntries(kept)});
}

export function forgetConnection(settings, id) {
    const all = settings.get_value(KEY).recursiveUnpack();
    delete all[id];
    write(settings, all);
}

/** The ways to a TV, also when it is not there at the moment. */
export function waysTo(settings, tv) {
    const ways = Object.keys(tv?.protocols ?? {});
    return ways.length || !tv ? ways : connectionOf(settings, tv.id).ways;
}

/** Remembers the ways that the TV has now. */
export function noteWays(settings, tv) {
    const ways = Object.keys(tv.protocols).sort();
    if (ways.length && ways.join() !== connectionOf(settings, tv.id).ways.join())
        noteConnection(settings, tv.id, {ways});
}

/** The way that the user has kept for this purpose, or empty. */
export function preferredWay(settings, tv, purpose) {
    const way = connectionOf(settings, tv.id).prefer[purpose];
    return waysTo(settings, tv).includes(way) ? way : '';
}

/** The choice in force: a TV with one way leaves nothing to choose. */
export function choiceInForce({choice, ways}) {
    if (ways.length < 2)
        return Purpose.WORK;
    return isPurpose(choice) || ways.includes(choice) ? choice : Purpose.WORK;
}

/**
 * Gives the one way that 0.3 had for all TVs to each TV we know.
 *
 * @param {string[]} ids
 */
export function moveOldChoice(settings, ids) {
    const way = settings.get_string(OLD_KEY);
    if (!way)
        return;
    const known = settings.get_value(KEY).recursiveUnpack();
    for (const id of ids) {
        if (id && !known[id])
            noteConnection(settings, id, {choice: way});
    }
    settings.reset(OLD_KEY);
}

function write(settings, all) {
    const packed = Object.entries(all).map(([id, saved]) => {
        const {choice, prefer, ways} = complete(saved);
        return [id, {
            choice: new GLib.Variant('s', choice),
            prefer: new GLib.Variant('a{ss}', prefer),
            ways: new GLib.Variant('as', ways),
        }];
    });
    settings.set_value(KEY, new GLib.Variant('a{sa{sv}}', Object.fromEntries(packed)));
}
