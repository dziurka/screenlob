// SPDX-License-Identifier: GPL-3.0-only
// The engine's address on the session bus. The app's own name, uuid and
// translation domain are in metadata.json and nowhere else.

export const ENGINE_NAME = 'io.github.dziurka.Screenlob.Engine1';
export const ENGINE_PATH = '/io/github/dziurka/Screenlob/Engine1';

/** The version of the D-Bus contract this extension understands. */
export const ENGINE_VERSION = 1;

/**
 * What only newer engines have: changing the protocol during a cast, and
 * telling how far connecting has come. All of it is optional.
 */
export const SET_PROTOCOL = 'SetProtocol';
export const StateField = {
    WANTED: 'protocol_wanted',
    FAILED: 'protocol_failed',
    FAILED_REASON: 'protocol_failed_reason',
    STEP: 'step',
};

/** Where install.sh puts the engine, its licences and the script that removes it all. */
export const INSTALL_DIR = ['.local', 'lib', 'screenlob'];

/** What a TV can show. */
export const Mode = {
    DESKTOP: 'desktop',
    MIRROR: 'mirror',
    WINDOW: 'window',
};

/** Stored for a TV instead of a mode: known, but ask on every click. */
export const ASK = 'ask';
