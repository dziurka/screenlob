// SPDX-License-Identifier: GPL-3.0-only
// Turns what the engine sends into plain objects the rest can rely on.
// Nothing here talks to the bus or draws anything.

import {StateField} from './constants.js';

const KNOWN_STATES = [
    'idle', 'connecting', 'needs_pin', 'casting', 'reconnecting', 'stopped',
];

const text = value => typeof value === 'string' ? value : '';

/**
 * @param {object} raw - the State property, already unpacked
 * @returns {object} a state where every field exists
 */
export function parseState(raw) {
    const state = KNOWN_STATES.includes(raw?.state) ? raw.state : 'idle';
    return {
        state,
        device: text(raw?.device),
        mode: text(raw?.mode),
        sound: text(raw?.sound),
        protocol: text(raw?.protocol),
        // Empty when the user has chosen the protocol.
        purpose: text(raw?.[StateField.PURPOSE]),
        // Another protocol that could do better, or empty.
        suggested: text(raw?.[StateField.SUGGESTED]),
        // The one that did not work, so the engine went back to the old one.
        purposeFailed: text(raw?.[StateField.PURPOSE_FAILED]),
        // The same for a protocol; after a purpose, the last one it tried.
        protocolFailed: text(raw?.[StateField.FAILED]),
        protocolFailedReason: text(raw?.[StateField.FAILED_REASON]),
        step: text(raw?.[StateField.STEP]),
        reason: text(raw?.reason),
        detail: text(raw?.detail),
        deadline: Number(raw?.deadline) || 0,
    };
}

/**
 * @param {object} raw - the Quality property, already unpacked
 * @returns {?{fps: number, delay: ?number}} null when there is nothing to tell;
 *     the delay is null when the way we are connected does not measure it
 */
export function parseQuality(raw) {
    if (!Number.isFinite(raw?.fps))
        return null;
    return {fps: raw.fps, delay: Number.isFinite(raw.delay) ? raw.delay : null};
}

/**
 * @param {object[]} raw - the Devices property, already unpacked
 * @returns {object[]} TVs sorted by name, each of them once
 */
export function parseDevices(raw) {
    const byId = new Map();
    for (const device of Array.isArray(raw) ? raw : []) {
        const id = text(device?.id);
        if (!id)
            continue;
        byId.set(id, {
            id,
            name: text(device.name) || id,
            model: text(device.model),
            software: text(device.software),
            protocols: device.protocols ?? {},
        });
    }
    return [...byId.values()].sort((a, b) => a.name.localeCompare(b.name));
}

/** True from the click on a TV until the cast is over. */
export function isActive({state}) {
    return state !== 'idle' && state !== 'stopped';
}
