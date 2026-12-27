// SPDX-License-Identifier: GPL-3.0-or-later
// Which icon stands for what. Ours are in the icons folder, the rest are GNOME's.

import Gio from 'gi://Gio';

import {Mode} from '../lib/constants.js';

const ICONS_DIR = Gio.File.new_for_uri(import.meta.url)
    .get_parent().get_parent().get_child('icons');

const own = name => new Gio.FileIcon({
    file: ICONS_DIR.get_child(`screenlob-${name}-symbolic.svg`),
});
const stock = name => new Gio.ThemedIcon({name: `${name}-symbolic`});

export const appIcon = () => own('off');
export const tvIcon = () => stock('tv');
export const chosenIcon = () => stock('object-select');
export const connectionIcon = () => stock('network-transmit-receive');
export const waitingIcon = () => stock('content-loading');
export const windowIcon = () => own('window');

export const modeIcon = mode =>
    own(Object.values(Mode).includes(mode) ? mode : 'off');

export const soundIcon = sound =>
    sound === 'computer' ? own('sound-computer') : stock('audio-speakers');

export const notificationsIcon = muted =>
    stock(muted ? 'notifications-disabled' : 'preferences-system-notifications');

/** For the tile and the top bar: off, on the way, or the mode on the TV. */
export function stateIcon({state, mode}) {
    switch (state) {
    case 'connecting':
    case 'needs_pin':
    case 'reconnecting':
        return own('connecting');
    case 'casting':
        return modeIcon(mode);
    default:
        return own('off');
    }
}
