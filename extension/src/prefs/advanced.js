// SPDX-License-Identifier: GPL-3.0-only
// For the curious. Everything is automatic until someone changes it.

import Adw from 'gi://Adw';
import Gio from 'gi://Gio';

import {gettext as _} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

import {choiceRow} from './choiceRow.js';
import {connectionRow} from './connection.js';
import {receiverRows} from './receiver.js';

export function advancedGroup(settings) {
    const expander = new Adw.ExpanderRow({
        title: _('For the Curious'),
        subtitle: _('Everything here is automatic. Changes apply to the next cast.'),
    });

    expander.add_row(connectionRow(settings));
    receiverRows(settings).forEach(row => expander.add_row(row));
    expander.add_row(choiceRow({
        title: _('Resolution'),
        subtitle: _('A higher one can add delay'),
        choices: [
            ['', _('Automatic')],
            ['1920x1080', '1920 × 1080'],
            ['1280x720', '1280 × 720'],
        ],
        value: settings.get_string('resolution'),
        onChanged: value => settings.set_string('resolution', value),
    }));
    expander.add_row(choiceRow({
        title: _('Bitrate'),
        subtitle: _('A lower one helps when the picture stutters'),
        choices: [
            [0, _('Automatic')],
            [6000, _('%d Mbit/s').format(6)],
            [10000, _('%d Mbit/s').format(10)],
            [20000, _('%d Mbit/s').format(20)],
        ],
        value: settings.get_uint('bitrate'),
        onChanged: value => settings.set_uint('bitrate', value),
    }));

    const quality = new Adw.SwitchRow({
        title: _('Show the delay and frame rate'),
        subtitle: _('In the menu, while casting'),
    });
    settings.bind('show-quality', quality, 'active', Gio.SettingsBindFlags.DEFAULT);
    expander.add_row(quality);

    const group = new Adw.PreferencesGroup();
    group.add(expander);
    return group;
}
