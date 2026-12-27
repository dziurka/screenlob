// SPDX-License-Identifier: GPL-3.0-only
// Puts what is known about the TV into the clipboard.

import Adw from 'gi://Adw';
import Gtk from 'gi://Gtk';

import {gettext as _} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

import {hasDetails, tvDetails} from '../lib/details.js';

export function detailsRow(settings, version, gnome) {
    const row = new Adw.ActionRow({
        title: _('Copy TV Details'),
        subtitle: hasDetails(settings)
            ? _('For reporting a problem with the TV you used last. The name you gave it stays out.')
            : _('For reporting a problem. Cast to a TV first.'),
        activatable: true,
    });
    const icon = new Gtk.Image({icon_name: 'edit-copy-symbolic'});
    row.add_suffix(icon);
    row.connect('activated', async () => {
        row.get_clipboard().set(await tvDetails(settings, version, gnome));
        icon.icon_name = 'object-select-symbolic';
        // Translators: The details of the TV are in the clipboard now
        row.subtitle = _('Copied');
    });
    return row;
}
