// SPDX-License-Identifier: GPL-3.0-or-later

import Adw from 'gi://Adw';
import Gtk from 'gi://Gtk';
import Pango from 'gi://Pango';

/**
 * A row with a drop-down list. GNOME's own cuts long names off, so this one
 * draws the names itself, always in full.
 *
 * @param {object} params
 * @param {string} params.title
 * @param {string} [params.subtitle]
 * @param {Array[]} params.choices - a stored value, its name and, if one line
 *     is not enough, what it is good for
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
        factory: closedFactory(),
    });
    row.list_factory = openFactory(row, choices);
    row.connect('notify::selected', () => {
        // A row that is going away has nothing selected.
        if (row.selected < values.length)
            onChanged(values[row.selected]);
    });
    return row;
}

/** The chosen name in the row itself: one line in full, the title wraps instead. */
function closedFactory() {
    const factory = new Gtk.SignalListItemFactory();
    factory.connect('setup', (_factory, item) => (item.child = new Gtk.Label()));
    factory.connect('bind', (_factory, item) => (item.child.label = item.item.string));
    return factory;
}

/** Names with their explanations, and a tick at the chosen one. */
function openFactory(row, choices) {
    const factory = new Gtk.SignalListItemFactory();
    const ticks = new Map();
    const showTicks = () => ticks.forEach((tick, item) =>
        (tick.opacity = item.position === row.selected ? 1 : 0));
    row.connect('notify::selected', showTicks);

    factory.connect('setup', (_factory, item) => {
        const lines = new Gtk.Box({
            orientation: Gtk.Orientation.VERTICAL,
            hexpand: true,
            valign: Gtk.Align.CENTER,
        });
        lines.append(wrapping());
        lines.append(wrapping(['dim-label', 'caption']));

        const line = new Gtk.Box({spacing: 12, margin_top: 3, margin_bottom: 3});
        line.append(lines);
        line.append(new Gtk.Image({icon_name: 'object-select-symbolic'}));
        item.child = line;
    });
    factory.connect('bind', (_factory, item) => {
        const [, name, description = ''] = choices[item.position];
        const lines = item.child.get_first_child();
        lines.get_first_child().label = name;
        lines.get_last_child().label = description;
        lines.get_last_child().visible = description !== '';
        item.accessible_label = name;
        item.accessible_description = description;
        ticks.set(item, item.child.get_last_child());
        showTicks();
    });
    factory.connect('unbind', (_factory, item) => ticks.delete(item));
    return factory;
}

function wrapping(cssClasses = []) {
    return new Gtk.Label({
        xalign: 0,
        wrap: true,
        wrap_mode: Pango.WrapMode.WORD_CHAR,
        // As wide as the text, up to this many letters.
        natural_wrap_mode: Gtk.NaturalWrapMode.NONE,
        max_width_chars: 40,
        css_classes: cssClasses,
    });
}
