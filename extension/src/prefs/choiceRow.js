// SPDX-License-Identifier: GPL-3.0-or-later

import Adw from 'gi://Adw';
import Gtk from 'gi://Gtk';

/**
 * A row with a drop-down list.
 *
 * @param {object} params
 * @param {string} params.title
 * @param {string} [params.subtitle]
 * @param {Array[]} params.choices - pairs of a stored value and its name
 * @param {any} params.value - the value to start with
 * @param {Function} params.onChanged - called with the new value
 * @returns {Adw.ComboRow}
 */
export function choiceRow({title, subtitle = '', choices, value, onChanged}) {
    const values = choices.map(([stored]) => stored);
    const row = new Adw.ComboRow({
        title,
        subtitle,
        use_markup: false,
        model: Gtk.StringList.new(choices.map(([, name]) => name)),
        selected: Math.max(0, values.indexOf(value)),
    });
    row.connect('notify::selected', () => {
        // A row that is going away has nothing selected.
        if (row.selected < values.length)
            onChanged(values[row.selected]);
    });
    return row;
}
