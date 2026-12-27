// SPDX-License-Identifier: GPL-3.0-only
// The engine's address on the session bus. The app's own name, uuid and
// translation domain are in metadata.json and nowhere else.

export const ENGINE_NAME = 'io.github.dziurka.Screenlob.Engine1';
export const ENGINE_PATH = '/io/github/dziurka/Screenlob/Engine1';

/** The version of the D-Bus contract this extension understands. */
export const ENGINE_VERSION = 1;

/**
 * What only newer engines have: a purpose instead of a protocol, changing both
 * during a cast, and telling how far connecting has come. All of it is optional.
 */
export const SET_PROTOCOL = 'SetProtocol';
export const SET_PURPOSE = 'SetPurpose';
export const StartOption = {
    PURPOSE: 'purpose',
    PREFER: 'prefer',
};
export const StateField = {
    FAILED: 'protocol_failed',
    FAILED_REASON: 'protocol_failed_reason',
    STEP: 'step',
    PURPOSE: 'purpose',
    PURPOSE_FAILED: 'purpose_failed',
    SUGGESTED: 'suggested',
};

/** Where install.sh puts the engine, its licenses and the script that removes it all. */
export const INSTALL_DIR = ['.local', 'lib', 'screenlob'];

/** What a TV can show. */
export const Mode = {
    DESKTOP: 'desktop',
    MIRROR: 'mirror',
    WINDOW: 'window',
};

/** What the user casts for. The engine picks the protocol that suits it. */
export const Purpose = {
    WORK: 'work',
    FILM: 'film',
};

/** Stored for a TV instead of a mode: known, but ask on every click. */
export const ASK = 'ask';
