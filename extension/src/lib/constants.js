// SPDX-License-Identifier: GPL-3.0-or-later
// The engine's address on the session bus. The app's own name, uuid and
// translation domain are in metadata.json and nowhere else.

export const ENGINE_NAME = 'org.screenlob.Engine1';
export const ENGINE_PATH = '/org/screenlob/Engine1';

/** The version of the D-Bus contract this extension understands. */
export const ENGINE_VERSION = 1;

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
