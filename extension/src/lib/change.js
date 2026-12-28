// SPDX-License-Identifier: GPL-3.0-only
// Changing the purpose or the way of a running cast: what was asked for, whether it
// worked, and what to remember of it for the TV.

import {connectionOf, isPurpose, noteChoice, noteConnection} from './connections.js';

export class ConnectionChange {
    /** @param {Gio.Settings} settings */
    constructor(settings) {
        this._settings = settings;
        this._reset();
    }

    _reset() {
        // Asked for during this cast and not in force yet: {id, choice, tried, before}.
        this._pending = null;
        // The suggestion that works now, until the user keeps it: the same fields.
        this._trial = null;
        // The suggestion that was turned down during this cast.
        this._declined = '';
        // The change ended because the user left the question for a PIN.
        this.cancelled = false;
    }

    /**
     * @param {string} id - the TV
     * @param {string} choice - see connections.js
     * @param {string} tried - the way that was suggested, or empty
     * @param {string} before - the way in use until now
     * @returns {object} for refused()
     */
    begin(id, choice, tried, before) {
        const pending = {id, choice, tried, before};
        this._pending = pending;
        this.cancelled = false;
        return pending;
    }

    /** The engine did not take it. Another one may have been asked for since. */
    refused(pending) {
        if (this._pending === pending)
            this._pending = null;
    }

    cancel() {
        this.cancelled = true;
    }

    /** Suggest this way no more until the next cast. */
    decline(purpose, way) {
        this._declined = `${purpose} ${way}`;
    }

    hasDeclined(purpose, way) {
        return this._declined === `${purpose} ${way}`;
    }

    /** Whether a suggestion works now, and the user has not said yet whether to keep it. */
    get onTrial() {
        return !!this._trial;
    }

    /** The way there was before the suggestion. */
    get wayBack() {
        return this._trial?.before ?? '';
    }

    /** Remembers the suggestion for the TV. */
    keep() {
        const {id, choice, tried} = this._trial;
        this._trial = null;
        if (isPurpose(choice)) {
            const {prefer} = connectionOf(this._settings, id);
            noteConnection(this._settings, id, {choice, prefer: {...prefer, [choice]: tried}});
        } else {
            noteChoice(this._settings, id, choice);
        }
    }

    end() {
        this._reset();
    }

    /**
     * Remembers a choice that has worked, and drops one that has not. A suggestion
     * is only on trial until the user keeps it.
     *
     * @param {string} inForce - the choice that the running cast has now
     * @param {string} protocol
     * @param {boolean} switched - the engine has just finished a change
     */
    settle(inForce, protocol, switched) {
        if (!this._pending)
            return;
        const pending = this._pending;
        const {id, choice, tried} = pending;
        const works = inForce === choice && (!tried || protocol === tried);
        if (works) {
            this._pending = null;
            this._trial = tried ? pending : null;
            if (!tried)
                noteChoice(this._settings, id, choice);
        } else if (switched) {
            this._pending = null;
            if (tried)
                this.decline(choice, tried);
        }
    }
}
