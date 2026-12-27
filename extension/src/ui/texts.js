// SPDX-License-Identifier: GPL-3.0-only
// Wording that more than one part of the menu needs.

import {gettext as _} from 'resource:///org/gnome/shell/extensions/extension.js';

import {Mode} from '../lib/constants.js';
import {Health} from '../lib/engine.js';
import {protocolChoices} from '../lib/protocols.js';
import {DASHCAST} from '../lib/receiver.js';

export function modeName(mode) {
    switch (mode) {
    case Mode.DESKTOP:
        return _('Extra desktop');
    case Mode.MIRROR:
        return _('Copy of the screen');
    case Mode.WINDOW:
        return _('One window');
    default:
        return '';
    }
}

/** @param {string} protocol - the engine's name for it, or empty */
export function protocolName(protocol) {
    if (!protocol)
        return '';
    const [, name] = protocolChoices(_).find(([key]) => key === protocol) ?? [];
    return name ?? protocol;
}

/** How far connecting has come, or null when the engine does not say. */
export function stepText(step) {
    switch (step) {
    case 'finding':
        return _('Looking for the TV…');
    case 'opening':
        return _('Opening the picture on the TV…');
    case 'waiting_for_picture':
        return _('Waiting for the picture…');
    default:
        return null;
    }
}

/**
 * Why a cast is over, or why a protocol did not work. The engine's own
 * "detail" goes to the log only.
 *
 * @param {string} reason - the engine's reason code
 * @param {object} about
 * @param {string} about.tvName
 * @param {string} [about.mode] - what was on the TV
 * @param {string} [about.receiver] - the app the TV had to open, see receiver.js
 */
export function endingText(reason, {tvName, mode = '', receiver = ''}) {
    switch (reason) {
    case 'tv_unreachable':
        return mode === Mode.DESKTOP
            ? _('Could not connect to %s. Your windows are on the computer screen.').format(tvName)
            : _('Could not connect to %s.').format(tvName);
    case 'wrong_pin':
        return _('%s did not accept the PIN.').format(tvName);
    case 'refused':
        return _('%s refused the connection.').format(tvName);
    case 'receiver_unavailable':
        return receiverText(receiver).format(tvName);
    case 'no_encoder':
        return _('This computer cannot prepare the picture for %s.').format(tvName);
    case 'capture_denied':
        return _('GNOME did not allow the screen to be captured.');
    case 'ended_on_tv':
        return _('Casting was ended on %s.').format(tvName);
    case 'failed':
        return _('The picture could not be sent to %s.').format(tvName);
    case 'window_closed':
        return _('The window you were showing has been closed.');
    default:
        return _('Something went wrong while casting to %s.').format(tvName);
    }
}

function receiverText(receiver) {
    if (receiver === DASHCAST)
        return _('%s could not open DashCast. Try another connection, or switch DashCast off in the casting settings.');
    if (receiver)
        return _('%s could not open the Screenlob app. Try another connection, or check the app ID in the casting settings.');
    // Which app is built in, only the engine knows.
    return _('%s could not open the app that shows the picture. Try another connection.');
}

/** @param {?object} quality - see parseQuality() */
export function qualityText(quality) {
    if (!quality)
        return _('Measuring the picture…');
    const {fps, delay} = quality;
    // Few frames are no fault: a still screen has nothing new to send.
    const still = _('A still screen needs only a few frames.');
    if (delay === null)
        return `${_('Frames per second: %d').format(fps)}\n${still}`;
    return `${_('Frames per second: %d, delay: about %d ms').format(fps, delay)}\n` +
        `${_('The delay is without the network.')} ${still}`;
}

/** What to say, and what to do about it, when there is no working engine. */
export function healthText(health) {
    switch (health) {
    case Health.MISSING:
        return {
            title: _('No casting engine'),
            body: _('It is a separate program that finds TVs and sends the picture. Install it and try again.'),
        };
    case Health.INCOMPATIBLE:
        return {
            title: _('Versions do not match'),
            body: _('Update both this extension and the casting engine, then try again.'),
        };
    default:
        return {
            title: _('Casting engine stopped'),
            body: _('Your windows and settings are safe. Try again to start it.'),
        };
    }
}
