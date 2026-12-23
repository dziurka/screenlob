// SPDX-License-Identifier: GPL-3.0-or-later
// Where the extra desktop is: four buttons around the computer screen.

import Adw from 'gi://Adw';
import Gtk from 'gi://Gtk';

import {gettext as _} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

export function desktopGroup(settings) {
    const row = new Adw.ActionRow({
        title: _('Position of the TV'),
        subtitle: _('Drag windows over this edge of the computer screen to move them to the TV'),
    });
    row.add_suffix(positionPicker(settings));

    const group = new Adw.PreferencesGroup({title: _('Extra Desktop')});
    group.add(row);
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
        label: _('Computer'),
        css_classes: ['dim-label'],
        margin_start: 6,
        margin_end: 6,
    }), 1, 1, 1, 1);

    const places = [
        ['above', _('Above'), 1, 0],
        ['left', _('Left'), 0, 1],
        ['right', _('Right'), 2, 1],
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
