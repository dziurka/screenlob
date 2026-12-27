// SPDX-License-Identifier: GPL-3.0-only
// Which app the TV opens to show our page. Used by the menu and by the
// preferences, so it must not import anything from GNOME Shell or GTK.

/** The engine's name for the app of somebody else. */
export const DASHCAST = 'dashcast';

/** @returns {?string} the ID as Google writes it, or null when it is not one */
export function parseAppId(text) {
    const id = text.trim().toUpperCase();
    return /^[0-9A-F]{8}$/.test(id) ? id : null;
}

/** What to tell the engine, or empty for the app that is built in. */
export function chosenReceiver(settings) {
    if (settings.get_boolean('use-dashcast'))
        return DASHCAST;
    return parseAppId(settings.get_string('cast-app-id')) ?? '';
}
