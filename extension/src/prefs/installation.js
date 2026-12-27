// SPDX-License-Identifier: GPL-3.0-only
// What install.sh has left on this computer. Somebody who got Screenlob in
// another way has none of it, and then the preferences do not offer it.

import Gio from 'gi://Gio';

import {pathOf} from '../lib/installed.js';

/** The text of an installed file, or an empty one. */
export function installedText(name) {
    try {
        const [, bytes] = Gio.File.new_for_path(pathOf(name)).load_contents(null);
        return new TextDecoder().decode(bytes).trim();
    } catch {
        return '';
    }
}
