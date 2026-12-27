// SPDX-License-Identifier: GPL-3.0-only
// What install.sh has left on this computer. Used by the menu and by the
// preferences, so it must not import anything from GNOME Shell or GTK.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import {INSTALL_DIR} from './constants.js';

/** Where a file of that name is, if it was installed. */
export const pathOf = name =>
    GLib.build_filenamev([GLib.get_home_dir(), ...INSTALL_DIR, name]);

/** Resolves to the text of a file, or to an empty one. */
export function readText(path) {
    return new Promise(resolve => Gio.File.new_for_path(path)
        .load_contents_async(null, (file, result) => {
            try {
                const [, bytes] = file.load_contents_finish(result);
                resolve(new TextDecoder().decode(bytes).trim());
            } catch {
                resolve('');
            }
        }));
}
