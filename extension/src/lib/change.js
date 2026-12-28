// SPDX-License-Identifier: GPL-3.0-only
// Changing the purpose or the way of a running cast: what was asked for, whether it
// worked, and what to remember of it for the TV.

import {connectionOf, isPurpose, noteConnection} from './connections.js';

export class ConnectionChange {
    /** @param {Gio.Settings} settings */
    constructor(settings) {
        this._settings = settings;
        this._reset();
    }

    _reset() {
        // Asked for during this cast and not in force yet: {id, choice, tried}.
        this._pending = null;
        // The suggestion that was taken / turned down during this cast.
        this._tried = null;
        this._declined = '';
        // The change ended because the user left the question for a PIN.
        this.cancelled = false;
    }

    /**
     * @param {string} id - the TV
     * @param {string} choice - see connections.js
     * @param {string} tried - for a purpose: the way to try first
     * @returns {object} for refused()
     */
    begin(id, choice, tried) {
        const pending = {id, choice, tried};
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

    end() {
        this._reset();
    }

    /**
     * Remembers a choice that has worked, and drops one that has not.
     *
     * @param {string} inForce - the choice that the running cast has now
     * @param {string} protocol
     * @param {boolean} switched - the engine has just finished a change
     */
    settle(inForce, protocol, switched) {
        if (!this._pending)
            return;
        const {id, choice, tried} = this._pending;
        const works = inForce === choice && (!tried || protocol === tried);
        if (works) {
            this._pending = null;
            this._remember(id, choice, tried);
        } else if (switched) {
            this._pending = null;
            if (tried)
                this.decline(choice, tried);
        }
    }

    _remember(id, choice, tried) {
        const {prefer} = connectionOf(this._settings, id);
        if (tried) {
            this._tried = {purpose: choice, way: tried};
            prefer[choice] = tried;
        } else if (this._tried && !isPurpose(choice) && choice !== this._tried.way) {
            // Tried, and left again.
            delete prefer[this._tried.purpose];
            this._tried = null;
        }
        noteConnection(this._settings, id, {choice, prefer});
    }
}
