// SPDX-License-Identifier: GPL-3.0-only
// Runs the build that the file "current" names, and swaps it when that changes.
//
// GNOME reads this file once per login, so it must not need any change: nothing to
// see, no texts, and nothing about what the builds do. See docs/live-update.md.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

Gio._promisify(Gio.File.prototype, 'load_contents_async', 'load_contents_finish');
Gio._promisify(Gio.File.prototype, 'replace_contents_bytes_async', 'replace_contents_finish');

const NAME = /^\d[\w.+~-]*$/;
/** An update touches the folder more than once. */
const WAIT_MS = 300;
/** A build that hangs must not keep all others from starting. */
const LIMIT_MS = 10000;

/** GNOME's logError() itself throws when somebody has thrown a mere text. */
const report = (error, message = '') =>
    logError(error instanceof Object ? error : new Error(`${error}`), message);

export default class ScreenlobLoader extends Extension {
    constructor(metadata) {
        super(metadata);
        // Changes whenever we are switched on or off, so that work in progress can tell.
        this._turn = 0;
        // What runs now: {name, build}.
        this._running = null;
        // What ran last. Behind a locked screen we are off, but a cast may go on.
        this._last = '';
        // Settled when all that ran before is gone.
        this._stopped = null;
        this._limitId = 0;
        this._endWait = null;
        // Settled when the file "running" names what runs.
        this._noted = Promise.resolve();
        // They do not work, and GNOME cannot read them again before the next login.
        this._broken = new Set();
    }

    async enable() {
        const turn = ++this._turn;
        this._waitId = 0;
        // Not while the first one is being started.
        this._swapping = true;
        try {
            this._monitor = this._file('current')
                .monitor_file(Gio.FileMonitorFlags.WATCH_MOVES, null);
            this._monitor.connect('changed', () => this._later(turn));
        } catch (e) {
            report(e, 'Screenlob cannot see updates before the next login');
        }

        await this._startAny(turn);
        if (turn !== this._turn)
            return;
        this._swapping = false;
        this._swap(turn).catch(report);
    }

    disable() {
        this._turn++;
        this._unwatch();
        this._endLimit();
        this._stop();
    }

    /**
     * Starts the first build that works. With none, an error for GNOME would be the
     * end until the next login, and so a new installation could not help.
     */
    async _startAny(turn) {
        const names = new Set([
            this._last, ...await this._names('current'), ...await this._names('running')]);
        for (const name of names) {
            if (turn !== this._turn)
                return;
            if (!name || this._broken.has(name) || !this._exists(name))
                continue;
            try {
                // One after the other, as only one can run.
                // eslint-disable-next-line no-await-in-loop
                await this._start(await this._load(name), turn);
                return;
            } catch (e) {
                report(e, `Screenlob ${name} does not start`);
            }
        }
        if (turn === this._turn)
            report(new Error('No build of Screenlob works. Install it again.'));
    }

    _unwatch() {
        if (this._waitId)
            GLib.source_remove(this._waitId);
        this._waitId = 0;
        this._monitor?.cancel();
        this._monitor = null;
    }

    _later(turn) {
        if (turn !== this._turn)
            return;
        if (this._waitId)
            GLib.source_remove(this._waitId);
        this._waitId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, WAIT_MS, () => {
            this._waitId = 0;
            this._swap(turn).catch(report);
            return GLib.SOURCE_REMOVE;
        });
    }

    /** Goes on until the build that is wanted runs, or cannot. */
    async _swap(turn) {
        // Whoever is at it already looks again before it is done.
        if (this._swapping || turn !== this._turn)
            return;
        this._swapping = true;
        try {
            // eslint-disable-next-line no-await-in-loop
            while (await this._swapOnce(turn));
        } finally {
            if (turn === this._turn)
                this._swapping = false;
        }
    }

    /** Resolves to true when it has to be called again. */
    async _swapOnce(turn) {
        const [wanted] = await this._names('current');
        if (turn !== this._turn || !wanted || this._broken.has(wanted))
            return false;
        if (!this._running) {
            if (this._exists(wanted))
                await this._startAny(turn);
            return turn === this._turn && !!this._running;
        }
        const {name: before, build} = this._running;
        if (wanted === before)
            return false;

        let next;
        try {
            next = await this._load(wanted);
        } catch (e) {
            if (turn === this._turn)
                this._tell(e, wanted);
            return false;
        }
        if (turn !== this._turn)
            return false;
        try {
            await build.readyToSwap?.();
        } catch (e) {
            report(e, `Screenlob ${before} cannot tell when to stop`);
        }
        // It may have taken hours.
        const [now] = await this._names('current');
        if (turn !== this._turn)
            return false;
        if (now !== wanted)
            return true;

        this._stop();
        try {
            await this._start(next, turn);
        } catch (e) {
            if (turn !== this._turn)
                return false;
            await this._startAny(turn);
            if (turn === this._turn)
                this._tell(e, wanted);
        }
        return turn === this._turn;
    }

    _tell(error, name) {
        report(error, `Screenlob ${name} does not start, so the one before goes on`);
        this._running?.build.swapFailed?.(error);
    }

    /** Resolves to a build that can be started, once. */
    async _load(name) {
        if (this._broken.has(name))
            throw new Error('It did not work before');
        const dir = this._file('v').get_child(name);
        // Without this file the folder is not there, or not complete, but may be later.
        const [bytes] = await dir.get_child('metadata.json').load_contents_async(null);
        try {
            const metadata = JSON.parse(new TextDecoder().decode(bytes));
            const {default: Build} = await import(dir.get_child('extension.js').get_uri());
            return {name, make: () => new Build({...metadata, dir, path: dir.get_path()})};
        } catch (e) {
            this._broken.add(name);
            throw e;
        }
    }

    async _start({name, make}, turn) {
        // There is one wait at a time, and it belongs to the turn that is on.
        if (turn !== this._turn)
            return;
        await this._untilStopped(turn);
        if (turn !== this._turn)
            return;
        try {
            const build = make();
            this._running = {name, build};
            if (!await this._inTime(this._enable(build), turn))
                throw new Error('It takes too long');
        } catch (e) {
            // Switched off halfway, a good one may fail as well.
            if (turn === this._turn) {
                this._broken.add(name);
                this._stop();
            }
            throw e;
        }
        if (turn !== this._turn)
            return;
        this._last = name;
        // One after the other, or an older name could be the one that stays.
        this._noted = this._noted.then(() => this._note(name)).catch(report);
    }

    /** GNOME does not wait for disable(), and can enable us again at once. */
    async _untilStopped(turn) {
        if (await this._inTime(this._stopped, turn))
            return;
        this._stopped = null;
        report(new Error('Screenlob does not stop, so the next build starts anyway'));
    }

    async _enable(build) {
        try {
            await build.enable();
        } finally {
            // Told to stop before it was done, it may have made something since.
            if (this._running?.build !== build)
                await this._end(build);
        }
    }

    /** Resolves to false when the promise takes too long. Switched off, we do not wait. */
    async _inTime(promise, turn) {
        let late = false;
        const limit = new Promise(resolve => {
            this._endWait = resolve;
            this._limitId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, LIMIT_MS, () => {
                this._limitId = 0;
                late = true;
                resolve();
                return GLib.SOURCE_REMOVE;
            });
        });
        try {
            await Promise.race([promise, limit]);
        } finally {
            if (turn === this._turn)
                this._endLimit();
        }
        return !late;
    }

    /** Whoever waits goes on, because GNOME waits for enable(). */
    _endLimit() {
        if (this._limitId)
            GLib.source_remove(this._limitId);
        this._limitId = 0;
        this._endWait?.();
        this._endWait = null;
    }

    _stop() {
        const build = this._running?.build;
        this._running = null;
        this._stopped = Promise.all([this._stopped, this._end(build)]);
    }

    async _end(build) {
        try {
            await build?.disable();
        } catch (e) {
            report(e, 'Screenlob did not stop cleanly');
        }
    }

    /** For the installer, which must not remove the build that runs. */
    async _note(name) {
        await this._file('running').replace_contents_bytes_async(
            new TextEncoder().encode(`${name}\n`), null, false,
            Gio.FileCreateFlags.REPLACE_DESTINATION, null);
    }

    /** The first word of every line. What a later version may add after it is ignored. */
    async _names(file) {
        try {
            const [bytes] = await this._file(file).load_contents_async(null);
            return new TextDecoder().decode(bytes).split('\n')
                .map(line => line.trim().split(/\s/)[0]).filter(name => NAME.test(name));
        } catch {
            return [];
        }
    }

    _exists(name) {
        return this._file('v').get_child(name).query_exists(null);
    }

    _file(name) {
        return this.dir.get_child(name);
    }
}
