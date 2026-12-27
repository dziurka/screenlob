// SPDX-License-Identifier: GPL-3.0-or-later
// The ways to reach a TV. Used by the menu and by the preferences, so it must
// not import anything from GNOME Shell or GTK; each brings its own gettext.

/**
 * @param {Function} _ - gettext
 * @returns {string[][]} what the engine calls it (empty for automatic), its
 *     name, and what it is good at
 */
export function protocolChoices(_) {
    return [
        ['', _('Automatic'), _('Chooses by itself, aims for a small delay')],
        ['web', _('TV web browser'), _('Smallest delay')],
        ['airplay', 'AirPlay', _('Smoother picture; asks for a code from the TV the first time')],
        ['cast', 'Google Cast', _('Works with most TVs, longer delay')],
    ];
}
