// SPDX-License-Identifier: GPL-3.0-only
// Wording that more than one part of the menu needs.

import {gettext as _} from 'resource:///org/gnome/shell/extensions/extension.js';

import {choiceName, wayName} from '../lib/connections.js';
import {Mode} from '../lib/constants.js';
import {Health} from '../lib/engine.js';
import {DASHCAST} from '../lib/receiver.js';

export function modeName(mode) {
    switch (mode) {
    case Mode.DESKTOP:
        // Translators: What the TV shows: a new, empty desktop next to the computer screen
        return _('Extra desktop');
    case Mode.MIRROR:
        return _('Copy of the screen');
    case Mode.WINDOW:
        // Translators: What the TV shows: a single window of one app
        return _('One window');
    default:
        return '';
    }
}

/** @param {string} protocol - the engine's name for it, or empty */
export function protocolName(protocol) {
    return wayName(_, protocol);
}

/** What goes on before there is a picture, or null when there is nothing to wait for. */
export function waitingText(state) {
    switch (state) {
    case 'connecting':
        return _('Connecting…');
    case 'needs_pin':
        return _('Enter the PIN');
    case 'reconnecting':
        return _('Reconnecting…');
    default:
        return null;
    }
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
 * @param {boolean} [about.otherWays] - the TV can be reached in more than one way
 */
export function endingText(reason, {tvName, mode = '', receiver = '', otherWays = false}) {
    switch (reason) {
    case 'tv_unreachable':
        return mode === Mode.DESKTOP
            ? _('Could not connect to %s. Your windows are on the computer screen.').format(tvName)
            : _('Could not connect to %s.').format(tvName);
    case 'wrong_pin':
        return _('%s did not accept the PIN.').format(tvName);
    case 'refused':
        return _('%s refused the connection.').format(tvName);
    case 'not_supported':
        // Translators: %s is the name of a TV. It probably demands a kind of encryption that we do not have
        return (otherWays
            ? _('%s seems to ask for a protection that Screenlob does not support. Try another connection.')
            : _('%s seems to ask for a protection that Screenlob does not support.')).format(tvName);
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
    return _('%s could not open the Screenlob app. Try another connection.');
}

/**
 * That a change during a cast did not work. The reason is there only when it
 * helps to do something about it.
 *
 * @param {object} state - see parseState()
 * @param {string} choice - in force again, see connections.js
 * @param {string} receiver - the app the TV had to open, see receiver.js
 */
export function failedChangeText(state, choice, receiver) {
    const {purposeFailed, protocolFailed, protocolFailedReason: reason, protocol} = state;
    // Within one purpose, or between two connections, the connection is the news.
    const names = purposeFailed && purposeFailed !== choice
        ? [purposeFailed, choice].map(name => choiceName(_, name))
        : [protocolFailed, protocol].map(protocolName);
    // Translators: Two connections, such as “AirPlay” and “Google Cast”, or “Film” and “Work”
    const text = _('%s did not work. Still using %s.').format(...names);

    let hint = '';
    if (reason === 'wrong_pin')
        hint = _('The PIN was wrong.');
    else if (reason === 'receiver_unavailable' && receiver === DASHCAST)
        hint = _('Switch DashCast off in the casting settings.');
    else if (reason === 'receiver_unavailable' && receiver)
        hint = _('Check the app ID in the casting settings.');
    return hint ? `${text} ${hint}` : text;
}

/** @param {?object} quality - see parseQuality() */
export function qualityText(quality) {
    if (!quality)
        return _('Measuring the picture…');
    const {fps, delay} = quality;
    // Translators: Frames per second
    const frames = _('%d fps').format(fps);
    // Translators: Milliseconds from the computer screen to the network
    return delay === null ? frames : `${frames} · ${_('about %d ms delay').format(delay)}`;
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
