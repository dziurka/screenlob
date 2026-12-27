// SPDX-License-Identifier: GPL-3.0-only
// Asks GitHub once a day whether there is a newer version, and installs it when
// the user says so. GitHub is told nothing but the name of this program.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Soup from 'gi://Soup?version=3.0';

import {gettext as _} from 'resource:///org/gnome/shell/extensions/extension.js';

import {installedScript, runScript} from './scripts.js';
import {isNewer, parseRelease} from './versions.js';

const ADDRESS = 'https://api.github.com/repos/dziurka/screenlob/releases/latest';
const DAY = 24 * 60 * 60;
/** Right after login there is enough going on. */
const FIRST_WAIT = 3 * 60;
/** Without an answer, for example when the network is off. */
const RETRY_WAIT = 60 * 60;

const now = () => Math.floor(GLib.get_real_time() / GLib.USEC_PER_SEC);

export class Updater {
    /**
     * @param {Gio.Settings} settings
     * @param {Caster} caster
     * @param {Notifier} notifier - of its own
     * @param {string} version - the running one
     */
    constructor(settings, caster, notifier, version) {
        this._settings = settings;
        this._caster = caster;
        this._notifier = notifier;
        this._version = version;
        this._cancellable = new Gio.Cancellable();
        this._session = new Soup.Session({user_agent: 'Screenlob', timeout: 30});
        this._timeoutId = 0;
        // Found, but not told yet.
        this._release = null;

        settings.connectObject('changed::check-for-updates', () => this._schedule(), this);
        caster.connectObject('changed', () => this._offer(), this);
        this._schedule();
    }

    destroy() {
        this._settings.disconnectObject(this);
        this._caster.disconnectObject(this);
        this._cancellable.cancel();
        this._session.abort();
        this._stopWaiting();
        this._notifier.clear();
    }

    get _testAddress() {
        return this._settings.get_string('update-address-for-tests');
    }

    _schedule(atLeast = this._testAddress ? 1 : FIRST_WAIT) {
        this._stopWaiting();
        if (!this._settings.get_boolean('check-for-updates')) {
            this._release = null;
            return;
        }
        const last = this._settings.get_int64('last-update-check');
        // A clock that was wrong once must not put it off for years.
        const left = last > now() ? 0 : last + DAY - now();
        this._timeoutId = GLib.timeout_add_seconds(
            GLib.PRIORITY_LOW, Math.max(atLeast, left), () => {
                this._timeoutId = 0;
                this._check().catch(logError);
                return GLib.SOURCE_REMOVE;
            });
    }

    _stopWaiting() {
        if (this._timeoutId)
            GLib.source_remove(this._timeoutId);
        this._timeoutId = 0;
    }

    async _check() {
        const text = await this._ask();
        if (this._cancellable.is_cancelled())
            return;
        if (text === null) {
            this._schedule(RETRY_WAIT);
            return;
        }
        this._settings.set_int64('last-update-check', now());
        this._schedule();
        const release = parseRelease(text);
        if (release && isNewer(release.version, this._version) &&
            this._settings.get_boolean('check-for-updates')) {
            this._release = release;
            this._offer();
        }
    }

    /** Resolves to the answer, empty for "there is none", or null without one. */
    _ask() {
        const message = Soup.Message.new('GET', this._testAddress || ADDRESS);
        return new Promise(resolve => {
            if (!message) {
                resolve(null);
                return;
            }
            this._session.send_and_read_async(
                message, GLib.PRIORITY_LOW, this._cancellable, (session, result) => {
                    try {
                        const bytes = session.send_and_read_finish(result);
                        const good = message.status_code === Soup.Status.OK;
                        resolve(good ? new TextDecoder().decode(bytes.toArray()) : '');
                    } catch {
                        resolve(null);
                    }
                });
        });
    }

    /** Once for each version, and never in the middle of a cast. */
    _offer() {
        const release = this._release;
        if (!release || this._caster.active)
            return;
        this._release = null;
        if (this._settings.get_string('offered-update') === release.version)
            return;
        this._settings.set_string('offered-update', release.version);
        this._notifier.show({
            // Translators: %s is a version, such as “0.4.0”
            title: _('Screenlob %s is available').format(release.version),
            buttons: [
                // Translators: Button: install the new version
                [_('Update'), () => this._update(release).catch(logError)],
                // Translators: Button: opens a page about the new version
                [_('What’s New'), () => this._open(release.page)],
            ],
        });
    }

    async _update({page}) {
        const script = installedScript('update.sh');
        if (!script) {
            this._open(page);
            return;
        }
        this._settings.set_string('updating-from', this._version);
        // When it works, the new version takes over from here, at the latest after a cast.
        const {ok, problem} = await runScript(script);
        if (!ok && !this._cancellable.is_cancelled())
            this.failed(problem);
    }

    /** The update that the user has asked for did not work. */
    failed(problem = '') {
        if (!this._settings.get_string('updating-from'))
            return;
        this._settings.reset('updating-from');
        this._notifier.show({title: _('Screenlob could not be updated'), body: problem});
    }

    /** Call when everything runs: if we are the new version, the update is done. */
    welcome() {
        const from = this._settings.get_string('updating-from');
        if (!from || from === this._version)
            return;
        this._settings.reset('updating-from');
        this._notifier.show({title: _('Screenlob is updated')});
    }

    _open(page) {
        try {
            Gio.AppInfo.launch_default_for_uri(page, global.create_app_launch_context(0, -1));
        } catch (e) {
            logError(e, 'Screenlob could not open its page');
        }
    }
}
