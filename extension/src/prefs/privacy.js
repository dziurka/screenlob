// SPDX-License-Identifier: GPL-3.0-only
// Sound and notifications. The icons follow the settings, as in the menu.

import Adw from 'gi://Adw';
import Gio from 'gi://Gio';
import Gtk from 'gi://Gtk';

import {gettext as _} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

import {choiceRow} from './choiceRow.js';

export function privacyGroup(settings) {
    const group = new Adw.PreferencesGroup({title: _('Sound and Privacy')});
    group.add(soundRow(settings));
    group.add(notificationsRow(settings));
    return group;
}

function soundRow(settings) {
    const icon = new Gtk.Image();
    const showIcon = sound => (icon.icon_name = sound === 'computer'
        ? 'screenlob-sound-computer-symbolic' : 'audio-speakers-symbolic');
    showIcon(settings.get_string('sound'));

    const row = choiceRow({
        title: _('Play sound on'),
        subtitle: _('You can switch while casting'),
        choices: [
            // Translators: Where the sound plays
            ['tv', _('TV')],
            // Translators: Where the sound plays
            ['computer', _('Computer')],
        ],
        value: settings.get_string('sound'),
        onChanged: sound => {
            settings.set_string('sound', sound);
            showIcon(sound);
        },
    });
    row.add_prefix(icon);
    return row;
}

function notificationsRow(settings) {
    const icon = new Gtk.Image();
    const row = new Adw.SwitchRow({
        title: _('Mute notifications during a copy of the screen'),
        subtitle: _('So nobody reads your messages on the TV'),
    });
    row.add_prefix(icon);

    const showIcon = () => (icon.icon_name = row.active
        ? 'notifications-disabled-symbolic' : 'preferences-system-notifications-symbolic');
    row.connect('notify::active', showIcon);
    settings.bind('mute-notifications', row, 'active', Gio.SettingsBindFlags.DEFAULT);
    showIcon();
    return row;
}
