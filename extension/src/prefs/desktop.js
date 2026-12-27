// SPDX-License-Identifier: GPL-3.0-only
// Where the extra desktop is, with four buttons around the computer screen, and its scale.

import Adw from 'gi://Adw';
import Gtk from 'gi://Gtk';

import {gettext as _} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

import {choiceRow} from './choiceRow.js';

export function desktopGroup(settings) {
    const row = new Adw.ActionRow({
        title: _('Position of the TV'),
        subtitle: _('Drag windows over this edge of the computer screen to move them to the TV'),
    });
    row.add_suffix(positionPicker(settings));

    const group = new Adw.PreferencesGroup({title: _('Extra Desktop')});
    group.add(row);
    group.add(choiceRow({
        // Translators: How large texts and buttons are, like in the display settings of GNOME
        title: _('Scale'),
        subtitle: _('How large things look on the TV'),
        choices: [
            // Translators: The scale of the computer screen is used for the TV too
            [0, _('Same as the main screen')],
            [1, '100%'],
            [1.25, '125%'],
            [1.5, '150%'],
            [2, '200%'],
        ],
        value: settings.get_double('scale'),
        onChanged: value => settings.set_double('scale', value),
    }));
    return group;
}

function positionPicker(settings) {
    const grid = new Gtk.Grid({
        row_spacing: 6,
        column_spacing: 6,
        column_homogeneous: true,
        margin_top: 12,
        margin_bottom: 12,
        valign: Gtk.Align.CENTER,
    });
    grid.attach(new Gtk.Label({
        // Translators: The computer screen, in the middle of the four places for the TV
        label: _('Computer'),
        css_classes: ['dim-label'],
        margin_start: 6,
        margin_end: 6,
    }), 1, 1, 1, 1);

    const places = [
        // Translators: Where the TV is, seen from the computer screen: above it
        ['above', _('Above'), 1, 0],
        // Translators: Where the TV is, seen from the computer screen: to the left of it
        ['left', _('Left'), 0, 1],
        // Translators: Where the TV is, seen from the computer screen: to the right of it
        ['right', _('Right'), 2, 1],
        // Translators: Where the TV is, seen from the computer screen: below it
        ['below', _('Below'), 1, 2],
    ];
    let first = null;
    for (const [value, label, column, line] of places) {
        const button = new Gtk.ToggleButton({
            label,
            group: first,
            active: settings.get_string('position') === value,
        });
        first ??= button;
        button.connect('toggled', () => {
            if (button.active)
                settings.set_string('position', value);
        });
        grid.attach(button, column, line, 1, 1);
    }
    return grid;
}
