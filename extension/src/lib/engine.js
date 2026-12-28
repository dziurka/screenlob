// SPDX-License-Identifier: GPL-3.0-only
// The only file that talks to the casting engine over D-Bus.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import {EventEmitter} from 'resource:///org/gnome/shell/misc/signals.js';

import {ENGINE_NAME, ENGINE_PATH, ENGINE_VERSION, SET_PROTOCOL, SET_PURPOSE} from './constants.js';
import {isActive, parseDevices, parseQuality, parseState} from './state.js';

const EngineProxy = Gio.DBusProxy.makeProxyWrapper(`
<node>
  <interface name="${ENGINE_NAME}">
    <property name="Version" type="u" access="read"/>
    <property name="Devices" type="aa{sv}" access="read"/>
    <property name="State" type="a{sv}" access="read"/>
    <property name="Quality" type="a{sv}" access="read"/>
    <method name="StartDiscovery"/>
    <method name="StopDiscovery"/>
    <method name="Start">
      <arg name="device" type="s" direction="in"/>
      <arg name="options" type="a{sv}" direction="in"/>
    </method>
    <method name="SetMode">
      <arg name="options" type="a{sv}" direction="in"/>
    </method>
    <method name="SetSound">
      <arg name="sound" type="s" direction="in"/>
    </method>
    <method name="${SET_PROTOCOL}">
      <arg name="protocol" type="s" direction="in"/>
    </method>
    <method name="${SET_PURPOSE}">
      <arg name="purpose" type="s" direction="in"/>
      <arg name="prefer" type="s" direction="in"/>
    </method>
    <method name="SubmitPin">
      <arg name="pin" type="s" direction="in"/>
    </method>
    <method name="Stop"/>
  </interface>
</node>`);

/** How the engine is doing, apart from what it is casting. */
export const Health = {
    // Running, or not needed yet. The bus starts it on the first call.
    OK: 'ok',
    MISSING: 'missing',
    CRASHED: 'crashed',
    INCOMPATIBLE: 'incompatible',
};

// Outlives switching off and on, which GNOME does at every lock of the screen.
let wokenSinceLogin = false;

/**
 * Signals:
 * - changed: TVs, the state or the health may be different now
 * - quality: only the measurements are new, about once a second
 * - ended (state, previous): a cast is over, whoever ended it
 */
export class Engine extends EventEmitter {
    constructor(logger) {
        super();
        this._logger = logger;
        this._cancellable = new Gio.Cancellable();
        this._proxy = null;
        // Quick Settings are open and want TVs / this engine has been told so.
        this._discovering = false;
        this._asked = false;
        this._wasRunning = false;
        // What quit() resolves to, while the engine is leaving: that is no crash.
        this._quitting = null;
        this._pauseId = 0;
        this.health = Health.OK;
        this.devices = [];
        this.state = parseState(null);
        this.quality = null;
        // Whether this engine knows purposes, also during a cast.
        this.knowsPurposes = false;
    }

    /** Connects without starting the engine. */
    async open() {
        try {
            const proxy = await EngineProxy.newAsync(
                Gio.DBus.session, ENGINE_NAME, ENGINE_PATH, this._cancellable,
                Gio.DBusProxyFlags.DO_NOT_AUTO_START_AT_CONSTRUCTION);
            if (this._cancellable.is_cancelled())
                return;
            this._proxy = proxy;
        } catch (e) {
            if (this._cancellable.is_cancelled())
                return;
            this._logger.warn(`No connection to the engine: ${e.message}`);
            this.health = Health.MISSING;
            this.emit('changed');
            return;
        }

        this._proxy.connectObject(
            'g-properties-changed', (_proxy, changed) => this._onChanged(changed),
            'notify::g-name-owner', () => this._onOwnerChanged(),
            this);
        this._read();
        this._askWhatItCan();
        this._wake();
        // Quick Settings may have been opened before the connection was ready.
        if (this._discovering)
            this.startDiscovery();
    }

    close() {
        if (this._discovering)
            this.stopDiscovery();
        this._proxy?.disconnectObject(this);
        this._cancellable.cancel();
        this._proxy = null;
        if (this._pauseId)
            GLib.source_remove(this._pauseId);
        this._pauseId = 0;
    }

    /**
     * Starts the engine once after login. If the last session was cut off, it
     * gives the computer its sound output back. It looks for no TVs and leaves
     * by itself. When there is no engine, the menu will say so later.
     */
    _wake() {
        if (wokenSinceLogin)
            return;
        wokenSinceLogin = true;
        Gio.DBus.session.call(
            'org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus',
            'StartServiceByName', new GLib.Variant('(su)', [ENGINE_NAME, 0]),
            null, Gio.DBusCallFlags.NONE, -1, null, null);
    }

    async startDiscovery() {
        this._discovering = true;
        this._asked = true;
        this._asked = await this._call('StartDiscovery');
    }

    stopDiscovery() {
        this._discovering = false;
        this._asked = false;
        // Do not wake up an engine only to tell it to stop looking.
        return this._running ? this._call('StopDiscovery') : true;
    }

    start(device, options) {
        return this._call('Start', device, options);
    }

    setMode(options) {
        return this._call('SetMode', options);
    }

    setSound(sound) {
        return this._call('SetSound', sound);
    }

    setProtocol(protocol) {
        return this._call(SET_PROTOCOL, protocol);
    }

    /**
     * @param {string} purpose
     * @param {string} prefer - the protocol to try first, empty for the usual order
     */
    setPurpose(purpose, prefer) {
        return this._call(SET_PURPOSE, purpose, prefer);
    }

    /** @param {string} pin - empty to give up on the protocol that wants it */
    submitPin(pin) {
        return this._call('SubmitPin', pin);
    }

    stop() {
        return this._running ? this._call('Stop') : true;
    }

    /** Ends an engine that has nothing to do. Resolves when it has left. */
    quit() {
        this._quitting ??= this._quit().finally(() => (this._quitting = null));
        return this._quitting;
    }

    async _quit() {
        if (!this._running || isActive(this.state))
            return;
        try {
            const owner = this._proxy.g_name_owner;
            const reply = await Gio.DBus.session.call(
                'org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus',
                'GetConnectionUnixProcessID', new GLib.Variant('(s)', [owner]), null,
                Gio.DBusCallFlags.NONE, -1, this._cancellable);
            const [pid] = reply.deepUnpack();
            // Asked last, as it may have been started on something.
            if (isActive(this.state))
                return;
            Gio.Subprocess.new(['kill', `${pid}`], Gio.SubprocessFlags.STDERR_SILENCE);
            for (let i = 0; i < 50 && this._proxy?.g_name_owner === owner; i++)
                // eslint-disable-next-line no-await-in-loop
                await this._pause(100);
        } catch (e) {
            // It has left by itself.
            if (!this._cancellable.is_cancelled())
                this._logger.log(`The engine was not ended: ${e.message}`);
        }
    }

    /** Never resolves when close() comes first. */
    _pause(ms) {
        return new Promise(resolve => {
            this._pauseId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, ms, () => {
                this._pauseId = 0;
                resolve();
                return GLib.SOURCE_REMOVE;
            });
        });
    }

    get _running() {
        return !!this._proxy?.g_name_owner;
    }

    /** Resolves to true when the engine accepted the call. */
    async _call(method, ...args) {
        if (!this._proxy)
            return false;

        try {
            await this._proxy[`${method}Async`](...args, this._cancellable);
            this._setHealth(this._versionHealth());
            return true;
        } catch (e) {
            if (this._cancellable.is_cancelled())
                return false;
            this._logger.warn(`${method} failed: ${e.message}`);
            this._setHealth(this._healthAfter(e));
            return false;
        }
    }

    _healthAfter(error) {
        if (error.matches?.(Gio.DBusError, Gio.DBusError.SERVICE_UNKNOWN) ||
            error.matches?.(Gio.DBusError, Gio.DBusError.NAME_HAS_NO_OWNER))
            return Health.MISSING;
        // It answered, so it is alive and only refused this one call.
        if (this._running && !error.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.TIMED_OUT))
            return this._versionHealth();
        return Health.CRASHED;
    }

    _versionHealth() {
        const version = this._proxy.get_cached_property('Version')?.unpack();
        return version === undefined || version === ENGINE_VERSION
            ? Health.OK : Health.INCOMPATIBLE;
    }

    _setHealth(health) {
        if (this.health === health)
            return;
        this.health = health;
        this.emit('changed');
    }

    _onOwnerChanged() {
        if (!this._running) {
            this._asked = false;
        } else if (this._discovering && !this._asked) {
            // It was installed or restarted while somebody was looking.
            this.startDiscovery();
        }
        this._read();
        this._askWhatItCan();
    }

    /** An older engine lacks some methods; the bus can list what it has. */
    async _askWhatItCan() {
        const owner = this._proxy.g_name_owner;
        let able = false;
        if (owner) {
            try {
                const reply = await Gio.DBus.session.call(
                    owner, ENGINE_PATH, 'org.freedesktop.DBus.Introspectable', 'Introspect',
                    null, new GLib.VariantType('(s)'), Gio.DBusCallFlags.NO_AUTO_START, -1,
                    this._cancellable);
                const [xml] = reply.deepUnpack();
                able = !!Gio.DBusNodeInfo.new_for_xml(xml)
                    .lookup_interface(ENGINE_NAME)?.lookup_method(SET_PURPOSE);
            } catch (e) {
                if (!this._cancellable.is_cancelled() && this._proxy.g_name_owner === owner)
                    this._logger.warn(`Cannot tell what the engine can do: ${e.message}`);
            }
        }
        // By now it may be another engine, which has been asked separately.
        if (this._proxy?.g_name_owner !== owner || this.knowsPurposes === able)
            return;
        this.knowsPurposes = able;
        this.emit('changed');
    }

    _onChanged(changed) {
        if (Object.keys(changed.deepUnpack()).join() !== 'Quality') {
            this._read();
            return;
        }
        this.quality = parseQuality(this._get('Quality'));
        this.emit('quality');
    }

    _get(name) {
        return this._running
            ? this._proxy.get_cached_property(name)?.recursiveUnpack() : null;
    }

    _read() {
        const previous = this.state;
        // An idle engine may leave when it likes, but not in the middle of work.
        // Checked here, as the properties vanish before the owner does.
        if (this._wasRunning && !this._running && !this._quitting &&
            (isActive(previous) || this._discovering))
            this.health = Health.CRASHED;
        this._wasRunning = this._running;
        this.devices = parseDevices(this._get('Devices'));
        this.state = parseState(this._get('State'));
        this.quality = parseQuality(this._get('Quality'));
        if (this._running)
            this.health = this._versionHealth();
        if (this.state.detail && this.state.detail !== previous.detail)
            this._logger.log(`${this.state.reason}: ${this.state.detail}`);

        this.emit('changed');
        if (isActive(previous) && !isActive(this.state))
            this.emit('ended', this.state, previous);
    }
}
