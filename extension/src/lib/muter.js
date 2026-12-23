// SPDX-License-Identifier: GPL-3.0-or-later
// Hides notification banners while a copy of the screen is on the TV,
// and puts everything back afterwards.
//
// "banners-hidden-by-us" is saved before the banners go off and cleared after
// they are back on. If the Shell dies in between, the next start finds the
// flag and finishes the job. If the user had Do Not Disturb on already, the
// flag is never set and nothing is touched.

import Gio from 'gi://Gio';

import {Mode} from './constants.js';

const FLAG = 'banners-hidden-by-us';
const BANNERS = 'show-banners';

export class Muter {
    constructor(settings, caster) {
        this._settings = settings;
        this._caster = caster;
        this._desktop = new Gio.Settings({
            schema_id: 'org.gnome.desktop.notifications',
        });
        // What the user clicked during this cast, null for nothing yet.
        this._choice = null;

        // Someone switched the banners on while we hid them: that wins.
        this._desktop.connectObject(`changed::${BANNERS}`, () => {
            if (this._desktop.get_boolean(BANNERS) && this._settings.get_boolean(FLAG)) {
                this._settings.set_boolean(FLAG, false);
                this._choice = false;
            }
            this._caster.emit('changed');
        }, this);
    }

    /** Call after every change of the engine's state. */
    sync() {
        const mirroring = this._caster.active && this._caster.state.mode === Mode.MIRROR;
        if (!mirroring)
            this._choice = null;

        const wanted = this._choice ?? this._settings.get_boolean('mute-notifications');
        if (mirroring && wanted)
            this._hide();
        else
            this._restore();
    }

    destroy() {
        this._desktop.disconnectObject(this);
        this._restore();
        this._desktop = null;
    }

    get muted() {
        return !this._desktop.get_boolean(BANNERS);
    }

    /** The user's own Do Not Disturb is on, so it is not ours to switch. */
    get mutedByUser() {
        return this.muted && !this._settings.get_boolean(FLAG);
    }

    toggle() {
        this._choice = !this.muted;
        this.sync();
    }

    _hide() {
        if (this.muted)
            return;
        this._settings.set_boolean(FLAG, true);
        Gio.Settings.sync();
        this._desktop.set_boolean(BANNERS, false);
    }

    _restore() {
        if (!this._settings.get_boolean(FLAG))
            return;
        // Banners first: a crash between the two lines then does no harm.
        this._desktop.set_boolean(BANNERS, true);
        this._settings.set_boolean(FLAG, false);
    }
}
