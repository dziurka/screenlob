// SPDX-License-Identifier: GPL-3.0-only
// Finds the moment when another build can take over and nobody notices.

import GLib from 'gi://GLib';

/** After a cast there may be something to read, such as why it has ended. */
const AFTER_CAST = 10;
/** The menu fades out. */
const AFTER_MENU = 1;

export class Farewell {
    /**
     * @param {Caster} caster
     * @param {PopupMenu} menu - the one with our button in it
     */
    constructor(caster, menu) {
        this._caster = caster;
        this._menu = menu;
        this._timeoutId = 0;
        this._wait = 0;
        this._resolve = null;
    }

    /** Resolves when there is no cast, the menu is closed and the engine has left. */
    ready() {
        return new Promise(resolve => {
            this._resolve = resolve;
            this._caster.connectObject('changed', () => this._check(), this);
            this._menu.connectObject('open-state-changed', () => this._check(), this);
            this._check();
        });
    }

    /** Without an answer, if there was none yet. */
    destroy() {
        this._caster.disconnectObject(this);
        this._menu.disconnectObject(this);
        this._stopWaiting();
        this._resolve = null;
    }

    get _busy() {
        return this._caster.active || this._menu.isOpen;
    }

    _check() {
        if (!this._resolve)
            return;
        if (this._busy) {
            this._stopWaiting();
            this._wait = Math.max(this._wait, this._caster.active ? AFTER_CAST : AFTER_MENU);
        } else if (!this._timeoutId) {
            this._timeoutId = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, this._wait, () => {
                this._timeoutId = 0;
                this._leave().catch(logError);
                return GLib.SOURCE_REMOVE;
            });
        }
    }

    /** The engine that runs is still the old one. The bus starts the new one. */
    async _leave() {
        await this._caster.engine.quit();
        if (!this._resolve)
            return;
        if (this._busy) {
            this._check();
            return;
        }
        const resolve = this._resolve;
        this.destroy();
        resolve();
    }

    _stopWaiting() {
        if (this._timeoutId)
            GLib.source_remove(this._timeoutId);
        this._timeoutId = 0;
    }
}
