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

const NAME = /^\d+\.\d+\.\d+-[0-9a-f]{8}$/;
/** An update touches the folder more than once. */
const WAIT_MS = 300;

export default class ScreenlobLoader extends Extension {
    constructor(metadata) {
        super(metadata);
        // Changes whenever we are switched on or off, so that work in progress can tell.
        this._turn = 0;
        // What runs now: {name, build}.
        this._running = null;
        // What ran last. Behind a locked screen we are off, but a cast may go on.
        this._last = '';
        // They do not work, and GNOME cannot read them again before the next login.
        this._broken = new Set();
    }

    async enable() {
        const turn = ++this._turn;
        this._swapping = false;
        this._waitId = 0;
        this._monitor = this._file('current')
            .monitor_file(Gio.FileMonitorFlags.WATCH_MOVES, null);
        this._monitor.connect('changed', () => this._later(turn));

        const names = new Set([this._last, ...await this._names()]);
        for (const name of names) {
            if (turn !== this._turn)
                return;
            if (!name || !this._exists(name))
                continue;
            try {
                // One after the other, as only one can run.
                // eslint-disable-next-line no-await-in-loop
                await this._start(await this._load(name), turn);
                break;
            } catch (e) {
                logError(e, `Screenlob ${name} does not start`);
            }
        }
        if (turn !== this._turn)
            return;
        if (!this._running) {
            this._unwatch();
            throw new Error('No build of Screenlob works. Install it again.');
        }
        this._swap(turn).catch(logError);
    }

    disable() {
        this._turn++;
        this._unwatch();
        this._stop();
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
            this._swap(turn).catch(logError);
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
        const [wanted] = await this._names();
        if (turn !== this._turn || !this._running)
            return false;
        const {name: before, build} = this._running;
        if (!wanted || wanted === before || this._broken.has(wanted))
            return false;

        let next;
        try {
            next = await this._load(wanted);
        } catch (e) {
            if (turn === this._turn)
                this._tell(build, e, wanted);
            return false;
        }
        if (turn !== this._turn)
            return false;
        await build.readyToSwap?.();
        // It may have taken hours.
        const [now] = await this._names();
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
            await this._start(await this._load(before), turn);
            if (turn === this._turn)
                this._tell(this._running.build, e, wanted);
        }
        return turn === this._turn;
    }

    _tell(build, error, name) {
        logError(error, `Screenlob ${name} does not start, so ${this._running.name} goes on`);
        build.swapFailed?.(error);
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
        if (turn !== this._turn)
            return;
        try {
            const build = make();
            this._running = {name, build};
            await build.enable();
        } catch (e) {
            this._broken.add(name);
            if (turn === this._turn)
                this._stop();
            throw e;
        }
        if (turn !== this._turn)
            return;
        this._last = name;
        this._note(name).catch(logError);
    }

    _stop() {
        const build = this._running?.build;
        this._running = null;
        try {
            build?.disable();
        } catch (e) {
            logError(e, 'Screenlob did not stop cleanly');
        }
    }

    /** For the installer, which must not remove the build that runs. */
    async _note(name) {
        await this._file('running').replace_contents_bytes_async(
            new TextEncoder().encode(`${name}\n`), null, false,
            Gio.FileCreateFlags.REPLACE_DESTINATION, null);
    }

    async _names() {
        try {
            const [bytes] = await this._file('current').load_contents_async(null);
            return new TextDecoder().decode(bytes).split('\n').filter(line => NAME.test(line));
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
