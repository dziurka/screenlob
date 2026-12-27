// SPDX-License-Identifier: GPL-3.0-only
// Which app the TV opens to show our page.

import Adw from 'gi://Adw';
import Gio from 'gi://Gio';

import {gettext as _} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

import {parseAppId} from '../lib/receiver.js';

export function receiverRows(settings) {
    const id = new Adw.EntryRow({
        title: _('Cast app ID, empty for the built-in one'),
        text: settings.get_string('cast-app-id'),
        show_apply_button: true,
    });
    const problem = new Adw.ActionRow({
        title: _('That is not an app ID. It has eight characters: digits and the letters A to F.'),
        use_markup: false,
        visible: false,
    });
    const complain = wrong => {
        problem.visible = wrong;
        if (wrong)
            id.add_css_class('error');
        else
            id.remove_css_class('error');
    };

    id.connect('changed', () => complain(false));
    id.connect('apply', () => {
        const wanted = id.text.trim() ? parseAppId(id.text) : '';
        if (wanted === null) {
            complain(true);
            return;
        }
        settings.set_string('cast-app-id', wanted);
        if (id.text !== wanted)
            id.text = wanted;
    });

    const dashcast = new Adw.SwitchRow({
        title: _('Use DashCast'),
        subtitle: _('Only if the Screenlob app stops working on your TV. DashCast is somebody else’s app.'),
    });
    settings.bind('use-dashcast', dashcast, 'active', Gio.SettingsBindFlags.DEFAULT);
    settings.bind('use-dashcast', id, 'sensitive',
        Gio.SettingsBindFlags.GET | Gio.SettingsBindFlags.INVERT_BOOLEAN);
    return [id, problem, dashcast];
}
