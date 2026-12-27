// SPDX-License-Identifier: GPL-3.0-only
// Everything a click can do: joins the engine with the user's settings.

import GLib from 'gi://GLib';

import {EventEmitter} from 'resource:///org/gnome/shell/misc/signals.js';

import {
    choiceInForce, connectionOf, isPurpose, moveOldChoice, noteConnection,
} from './connections.js';
import {ASK, Mode, StartOption} from './constants.js';
import {Engine, Health} from './engine.js';
import {readText} from './installed.js';
import {rememberedMode, rememberedTvs, rememberTv} from './memory.js';
import {chosenReceiver} from './receiver.js';
import {isActive, parseState} from './state.js';
import {primaryConnector, windowExists} from './windows.js';

const s = value => new GLib.Variant('s', value);
const u = value => new GLib.Variant('u', value);
const t = value => new GLib.Variant('t', value);

/** Signals: the same as Engine's. */
export class Caster extends EventEmitter {
    /**
     * @param {Gio.Settings} settings
     * @param {object} logger
     * @param {object} running
     * @param {string} running.version - of the code that is running
     * @param {string} running.metadataPath - tells the version that is installed
     */
    constructor(settings, logger, {version, metadataPath}) {
        super();
        this._version = version;
        this._metadataPath = metadataPath;
        // Another version is installed. This one goes on until the next login,
        // but it does not match the new engine.
        this.outdated = false;
        this._settings = settings;
        this.engine = new Engine(logger);
        // The engine refused the last thing the user asked for.
        this.refused = false;
        // Shown until the engine tells its own state.
        this._starting = null;
        // A running cast is being moved to another protocol.
        this.switching = false;
        this._wasCasting = false;
        // Asked for during this cast and not in force yet: {id, choice, tried}.
        this._pending = null;
        // The suggestion that was taken / turned down during this cast.
        this._tried = null;
        this._kept = '';
        // The change ended because the user left the question for a PIN.
        this._cancelled = false;
        moveOldChoice(settings,
            [...rememberedTvs(settings).map(tv => tv.id), this._lastCast().id]);

        this.engine.connectObject(
            'changed', () => this._onEngineChanged(),
            'quality', () => this.emit('quality'),
            'ended', (_engine, state, previous) => this.emit('ended', state, previous),
            this);
    }

    open() {
        this.lookForUpdate();
        return this.engine.open();
    }

    /** Reads which version is installed now. */
    async lookForUpdate() {
        const text = await readText(this._metadataPath);
        let installed = '';
        try {
            installed = JSON.parse(text)['version-name'];
        } catch {
            // Just being replaced, or gone.
        }
        const outdated = !!installed && installed !== this._version;
        if (outdated === this.outdated)
            return;
        this.outdated = outdated;
        this.emit('changed');
    }

    close() {
        this.engine.disconnectObject(this);
        this.engine.close();
    }

    /** The engine's state, or "connecting" from the click until it has heard of it. */
    get state() {
        return this._starting ?? this.engine.state;
    }

    get active() {
        return isActive(this.state);
    }

    /** The TV that is casting now, or the last one that was. */
    get currentTv() {
        const last = this._lastCast();
        const id = this.state.device || last.id;
        if (!id)
            return null;
        return this.findTv(id) ??
            {id, name: id === last.id ? last.name : id, protocols: {}, model: '', software: ''};
    }

    /** The TV if it can be seen in the network now, or null. */
    findTv(id) {
        return this.engine.devices.find(device => device.id === id) ?? null;
    }

    /** What a click on this TV shows, or null when it has to ask. */
    modeFor(id) {
        const mode = rememberedMode(this._settings, id);
        return Object.values(Mode).includes(mode) ? mode : null;
    }

    /** False when the user told us to ask about this TV every time. */
    wantsToRemember(id) {
        return rememberedMode(this._settings, id) !== ASK;
    }

    remember(tv, mode) {
        rememberTv(this._settings, tv, mode);
    }

    /** False when the TV is not there, and then nothing happens. */
    start(tv, mode, windowId = 0) {
        if (this.outdated || !this.findTv(tv.id))
            return false;
        const options = {
            ...this._modeOptions(mode, windowId),
            sound: s(this._settings.get_string('sound')),
            ...this._pictureOptions(),
        };
        return this._start(tv, options);
    }

    /** The last cast once more, with the same options, if the TV is there. */
    startAgain() {
        const {id, options} = this._lastCast();
        const tv = this.findTv(id);
        if (this.outdated || !tv)
            return false;
        return this._start(tv, options);
    }

    /** The app and the connection may have been changed since these options. */
    _start(tv, options) {
        this._noteWays(tv);
        const {receiver: _old, protocol: _older, ...kept} = options;
        const noted = {...kept, ...this._receiverOption()};
        const {choice, options: connection} = this._connectionOptions(tv);
        this._noteLastCast(tv, noted, {
            choice, used: '', model: tv.model, software: tv.software,
        });
        if (!isActive(this.engine.state)) {
            this._before = JSON.stringify(this.engine.state);
            this._starting = parseState({
                state: 'connecting', device: tv.id, mode: noted.mode.unpack(),
            });
            this.emit('changed');
        }
        return this._ask(this.engine.start(tv.id, {...noted, ...connection}));
    }

    /** Whether the TV of the last cast is there to be started once more. */
    get canTryNow() {
        return !!this.findTv(this._lastCast().id);
    }

    /** False when the window of the last cast is gone. */
    get canStartAgain() {
        const {id, options} = this._lastCast();
        const window = options.window?.unpack();
        return !!id && (window === undefined || windowExists(window));
    }

    async setMode(mode, windowId = 0) {
        const options = this._modeOptions(mode, windowId);
        const tv = this.currentTv;
        const accepted = await this._ask(this.engine.setMode(options));
        if (accepted) {
            const {sound, receiver, resolution, bitrate} = this._lastCast().options;
            const kept = Object.entries({sound, receiver, resolution, bitrate})
                .filter(([, value]) => value);
            this._noteLastCast(tv, {...Object.fromEntries(kept), ...options});
        }
        return accepted;
    }

    async setSound(sound) {
        const tv = this.currentTv;
        const accepted = await this._ask(this.engine.setSound(sound));
        if (accepted)
            this._noteLastCast(tv, {...this._lastCast().options, sound: s(sound)});
        return accepted;
    }

    /**
     * Changes the purpose or the way of the running cast. It is remembered for
     * this TV once the picture has arrived.
     *
     * @param {string} choice - see connections.js
     * @param {string} tried - for a purpose: the way to try first
     */
    async choose(choice, tried = '') {
        const {id} = this.currentTv;
        const pending = {id, choice, tried};
        // Noted first: the news can come before the answer.
        this._pending = pending;
        this._cancelled = false;
        const accepted = await this._ask(isPurpose(choice)
            ? this.engine.setPurpose(choice, tried || this._preferred(this.currentTv, choice))
            : this.engine.setProtocol(choice));
        if (!accepted && this._pending === pending)
            this._pending = null;
        return accepted;
    }

    /** Whether to tell that the last change did not work. */
    get changeFailed() {
        return !!this.state.protocolFailed && !this._cancelled;
    }

    /** What is in force now: a purpose, or the way the user has chosen. */
    get choice() {
        return this.state.purpose || this.state.protocol;
    }

    /** The ways to reach the TV that is casting. */
    get ways() {
        return this._waysTo(this.currentTv);
    }

    /** With one way there is nothing to choose. */
    get hasChoice() {
        return this.engine.knowsPurposes && this.ways.length > 1;
    }

    /** A way that may do better than the one in use, or empty. */
    get suggestion() {
        const {state, purpose, protocol, suggested} = this.state;
        const useful = state === 'casting' && this.hasChoice &&
            suggested !== protocol && this.ways.includes(suggested);
        return useful && this._kept !== `${purpose} ${suggested}` ? suggested : '';
    }

    trySuggestion() {
        const {purpose, suggested} = this.state;
        return purpose ? this.choose(purpose, suggested) : this.choose(suggested);
    }

    /** Says no more about it until the next cast. */
    keepConnection() {
        this._kept = `${this.state.purpose} ${this.state.suggested}`;
        this.emit('changed');
    }

    stop() {
        this._starting = null;
        this.emit('changed');
        return this.engine.stop();
    }

    /** Leaves the question for a PIN: back to the old protocol, if there is one. */
    cancelPin() {
        if (!this.switching)
            return this.stop();
        this._cancelled = true;
        return this.engine.submitPin('');
    }

    /** Whether the way we are connected can carry sound at all. */
    get hasSound() {
        const protocol = this.currentTv?.protocols[this.state.protocol];
        return protocol?.sound ?? true;
    }

    /** The TV was asked to play the sound, but the computer still does. */
    get soundRefused() {
        return this.hasSound && this.state.state === 'casting' &&
            this.state.sound === 'computer' &&
            this._lastCast().options.sound?.unpack() === 'tv';
    }

    /** The app that the TV was asked to open, empty for the built-in one. */
    get receiver() {
        return this._lastCast().options.receiver?.unpack() ?? '';
    }

    /** For the curious, who have switched it on. */
    get showsQuality() {
        return this._settings.get_boolean('show-quality');
    }

    clearRefusal() {
        this.refused = false;
    }

    _onEngineChanged() {
        // Any news will do: a start can also fail before it was "connecting".
        if (this.engine.health !== Health.OK ||
            JSON.stringify(this.engine.state) !== this._before)
            this._starting = null;
        const {state} = this.state;
        const switched = this.switching && state === 'casting';
        if (state === 'connecting' || state === 'needs_pin')
            this.switching ||= this._wasCasting;
        else
            this.switching = false;
        this._wasCasting = state === 'casting';

        this._settle(switched);
        this._noteWhatWorked();
        for (const {id} of rememberedTvs(this._settings)) {
            const tv = this.findTv(id);
            if (tv)
                this._noteWays(tv);
        }
        this.emit('changed');
    }

    /**
     * Remembers a choice that has worked, and drops one that has not.
     *
     * @param {boolean} switched - the engine has just finished a change
     */
    _settle(switched) {
        if (!this.active) {
            this._pending = this._tried = null;
            this._kept = '';
            this._cancelled = false;
        }
        if (!this._pending || this.state.state !== 'casting')
            return;

        const {id, choice, tried} = this._pending;
        const works = this.choice === choice && (!tried || this.state.protocol === tried);
        if (works) {
            this._pending = null;
            this._rememberChoice(id, choice, tried);
        } else if (switched) {
            this._pending = null;
            // Not again in the same cast.
            if (tried)
                this._kept = `${choice} ${tried}`;
        }
    }

    _rememberChoice(id, choice, tried) {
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

    /** The ways to a TV, also when it is not there at the moment. */
    _waysTo(tv) {
        const ways = Object.keys(tv?.protocols ?? {});
        return ways.length || !tv ? ways : connectionOf(this._settings, tv.id).ways;
    }

    _noteWays(tv) {
        const ways = Object.keys(tv.protocols).sort();
        if (ways.length && ways.join() !== connectionOf(this._settings, tv.id).ways.join())
            noteConnection(this._settings, tv.id, {ways});
    }

    _preferred(tv, purpose) {
        const way = connectionOf(this._settings, tv.id).prefer[purpose];
        return this._waysTo(tv).includes(way) ? way : '';
    }

    _connectionOptions(tv) {
        const choice = choiceInForce(
            {...connectionOf(this._settings, tv.id), ways: this._waysTo(tv)});
        if (!isPurpose(choice))
            return {choice, options: {protocol: s(choice)}};
        if (!this.engine.knowsPurposes)
            return {choice, options: {}};
        const prefer = this._preferred(tv, choice);
        return {choice, options: {
            [StartOption.PURPOSE]: s(choice),
            ...prefer ? {[StartOption.PREFER]: s(prefer)} : {},
        }};
    }

    async _ask(call) {
        this.refused = false;
        const accepted = await call;
        this.refused = !accepted;
        if (this.refused) {
            this._starting = null;
            this.emit('changed');
        }
        return accepted;
    }

    _modeOptions(mode, windowId) {
        const options = {mode: s(mode)};
        if (mode === Mode.DESKTOP) {
            options.position = s(this._settings.get_string('position'));
            const scale = this._settings.get_double('scale');
            if (scale)
                options.scale = new GLib.Variant('d', scale);
        } else if (mode === Mode.MIRROR)
            options.connector = s(primaryConnector());
        else if (mode === Mode.WINDOW)
            options.window = t(windowId);
        return options;
    }

    _receiverOption() {
        const receiver = chosenReceiver(this._settings);
        return receiver ? {receiver: s(receiver)} : {};
    }

    _pictureOptions() {
        const options = {};
        const resolution = this._settings.get_string('resolution');
        if (resolution)
            options.resolution = s(resolution);
        const bitrate = this._settings.get_uint('bitrate');
        if (bitrate)
            options.bitrate = u(bitrate);
        return options;
    }

    /** For the details that can be copied, see details.js. */
    _noteWhatWorked() {
        const {state, device, protocol} = this.state;
        const {id, name, options, about} = this._lastCast();
        if (state !== 'casting' || device !== id)
            return;
        if (about.used !== protocol || about.choice !== this.choice)
            this._noteLastCast({id, name}, options, {used: protocol, choice: this.choice});
    }

    /** @param {object} [about] - what details.js wants to know, if it is new */
    _noteLastCast(tv, options, about = {}) {
        const strings = {...this._lastCast().about, ...about, id: tv.id, name: tv.name};
        this._settings.set_value('last-cast', new GLib.Variant('a{sv}', {
            ...Object.fromEntries(Object.entries(strings).map(([key, text]) => [key, s(text)])),
            options: new GLib.Variant('a{sv}', options),
        }));
    }

    _lastCast() {
        const {id, name, options, ...about} = this._settings.get_value('last-cast').deepUnpack();
        return {
            id: id?.unpack() ?? '',
            name: name?.unpack() ?? '',
            options: options?.deepUnpack() ?? {},
            about: Object.fromEntries(
                Object.entries(about).map(([key, value]) => [key, value.unpack()])),
        };
    }
}
