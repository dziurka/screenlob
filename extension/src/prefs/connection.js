// SPDX-License-Identifier: GPL-3.0-or-later
// How to reach the TV, and what each way is good at.

import Gio from 'gi://Gio';

import {gettext as _} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

import {ENGINE_NAME, ENGINE_PATH} from '../lib/constants.js';
import {parseDevices} from '../lib/state.js';
import {choiceRow} from './choiceRow.js';

export function connectionRow(settings) {
    let tvs = [];
    const row = choiceRow({
        title: _('Connection'),
        choices: [
            ['', _('Automatic'), _('Chooses by itself, aims for a small delay')],
            ['web', _('TV web browser'), _('Smallest delay')],
            ['airplay', 'AirPlay', _('Smoother picture; asks for a code from the TV the first time')],
            ['cast', 'Google Cast', _('Works with most TVs, longer delay')],
        ],
        value: settings.get_string('protocol'),
        onChanged: value => {
            settings.set_string('protocol', value);
            describe();
        },
    });

    const describe = () => {
        const chosen = settings.get_string('protocol');
        const silent = tvs.filter(tv => tv.protocols[chosen]?.sound === false);
        if (silent.length)
            row.subtitle = _('Picture only, no sound: %s').format(silent.map(tv => tv.name).join(', '));
        else if (chosen)
            row.subtitle = _('From the next cast on, if the TV supports it');
        else
            row.subtitle = _('Automatic aims for the smallest delay');
    };
    describe();
    knownTvs().then(found => {
        tvs = found;
        describe();
    });
    return row;
}

/** The TVs a running engine has found. Never starts the engine. */
async function knownTvs() {
    try {
        const proxy = await new Promise((resolve, reject) => Gio.DBusProxy.new_for_bus(
            Gio.BusType.SESSION, Gio.DBusProxyFlags.DO_NOT_AUTO_START, null,
            ENGINE_NAME, ENGINE_PATH, ENGINE_NAME, null, (_source, result) => {
                try {
                    resolve(Gio.DBusProxy.new_for_bus_finish(result));
                } catch (e) {
                    reject(e);
                }
            }));
        return parseDevices(proxy.get_cached_property('Devices')?.recursiveUnpack());
    } catch {
        return [];
    }
}
