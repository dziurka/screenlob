// SPDX-License-Identifier: GPL-3.0-only
// Everything a click can do: joins the engine with the user's settings.

import GLib from 'gi://GLib';

import {EventEmitter} from 'resource:///org/gnome/shell/misc/signals.js';

import {ASK, Mode} from './constants.js';
import {Engine} from './engine.js';
import {rememberedMode, rememberTv} from './memory.js';
import {chosenReceiver} from './receiver.js';
import {isActive} from './state.js';
import {primaryConnector, windowExists} from './windows.js';

const s = value => new GLib.Variant('s', value);
const u = value => new GLib.Variant('u', value);
const t = value => new GLib.Variant('t', value);

/** Signals: the same as Engine's. */
export class Caster extends EventEmitter {
    constructor(settings, logger) {
        super();
        this._settings = settings;
        this.engine = new Engine(logger);
        // The engine refused the last thing the user asked for.
        this.refused = false;
        // A running cast is being moved to another protocol.
        this.switching = false;
        this._wasCasting = false;
        this._protocolBefore = '';

        this.engine.connectObject(
            'changed', () => this._onEngineChanged(),
            'quality', () => this.emit('quality'),
            'ended', (_engine, state, previous) => this.emit('ended', state, previous),
            this);
    }

    open() {
        return this.engine.open();
    }

    close() {
        this.engine.disconnectObject(this);
        this.engine.close();
    }

    get state() {
        return this.engine.state;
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
            {id, name: id === last.id ? last.name : id, protocols: {}};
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
        if (!this.findTv(tv.id))
            return false;
        const options = {
            ...this._modeOptions(mode, windowId),
            sound: s(this._settings.get_string('sound')),
            ...this._advancedOptions(tv),
        };
        this._noteLastCast(tv, options);
        return this._ask(this.engine.start(tv.id, options));
    }

    /** The last cast once more, with the same options, if the TV is there. */
    startAgain() {
        const {id, options} = this._lastCast();
        const tv = this.findTv(id);
        if (!tv)
            return false;
        // Another app may have been chosen because this one did not work.
        const {receiver: _old, ...others} = options;
        const now = {...others, ...this._receiverOption()};
        this._noteLastCast(tv, now);
        return this._ask(this.engine.start(id, now));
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
            const {sound, protocol, receiver, resolution, bitrate} = this._lastCast().options;
            const kept = Object.entries({sound, protocol, receiver, resolution, bitrate})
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

    /** For this cast only: the preferences stay as they are. */
    async setProtocol(protocol) {
        const tv = this.currentTv;
        const before = this._lastCast().options.protocol?.unpack() ?? '';
        this._protocolBefore = before;
        // Noted first: the news that it failed can come before the answer.
        this._noteProtocol(tv, protocol);
        const accepted = await this._ask(this.engine.setProtocol(protocol));
        if (!accepted)
            this._noteProtocol(tv, before);
        return accepted;
    }

    /** The choice in force, empty for automatic: not one that did not work. */
    get chosenProtocol() {
        const {protocol, protocolWanted} = this.state;
        return protocolWanted && protocol ? protocol : protocolWanted;
    }

    /** Leaves the question for a PIN: back to the old protocol, if there is one. */
    cancelPin() {
        return this.switching ? this.engine.submitPin('') : this.engine.stop();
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
        const {state, protocolFailed} = this.state;
        if (state === 'connecting' || state === 'needs_pin')
            this.switching ||= this._wasCasting;
        else
            this.switching = false;
        this._wasCasting = state === 'casting';

        // Back on the old way, so starting again must not try the other one.
        if (protocolFailed && this._lastCast().options.protocol?.unpack() === protocolFailed)
            this._noteProtocol(this.currentTv, this._protocolBefore);
        this.emit('changed');
    }

    _noteProtocol(tv, protocol) {
        const {protocol: _old, ...options} = this._lastCast().options;
        if (protocol)
            options.protocol = s(protocol);
        this._noteLastCast(tv, options);
    }

    async _ask(call) {
        this.refused = false;
        const accepted = await call;
        this.refused = !accepted;
        if (this.refused)
            this.emit('changed');
        return accepted;
    }

    _modeOptions(mode, windowId) {
        const options = {mode: s(mode)};
        if (mode === Mode.DESKTOP)
            options.position = s(this._settings.get_string('position'));
        else if (mode === Mode.MIRROR)
            options.connector = s(primaryConnector());
        else if (mode === Mode.WINDOW)
            options.window = t(windowId);
        return options;
    }

    _receiverOption() {
        const receiver = chosenReceiver(this._settings);
        return receiver ? {receiver: s(receiver)} : {};
    }

    _advancedOptions(tv) {
        const options = this._receiverOption();
        // A TV that lacks the preferred protocol falls back to automatic.
        const protocol = this._settings.get_string('protocol');
        if (protocol && tv.protocols[protocol])
            options.protocol = s(protocol);
        const resolution = this._settings.get_string('resolution');
        if (resolution)
            options.resolution = s(resolution);
        const bitrate = this._settings.get_uint('bitrate');
        if (bitrate)
            options.bitrate = u(bitrate);
        return options;
    }

    _noteLastCast(tv, options) {
        this._settings.set_value('last-cast', new GLib.Variant('a{sv}', {
            id: s(tv.id),
            name: s(tv.name),
            options: new GLib.Variant('a{sv}', options),
        }));
    }

    _lastCast() {
        const {id, name, options} = this._settings.get_value('last-cast').deepUnpack();
        return {
            id: id?.unpack() ?? '',
            name: name?.unpack() ?? '',
            options: options?.deepUnpack() ?? {},
        };
    }
}
