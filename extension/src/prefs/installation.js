// SPDX-License-Identifier: GPL-3.0-or-later
// What install.sh has left on this computer. Somebody who got Screenlob in
// another way has none of it, and then the preferences do not offer it.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import {INSTALL_DIR} from '../lib/constants.js';

const pathOf = name => GLib.build_filenamev([GLib.get_home_dir(), ...INSTALL_DIR, name]);

/** The text of an installed file, or an empty one. */
export function installedText(name) {
    try {
        const [, bytes] = Gio.File.new_for_path(pathOf(name)).load_contents(null);
        return new TextDecoder().decode(bytes).trim();
    } catch {
        return '';
    }
}

/** The script that removes everything, or null. */
export function uninstaller() {
    const path = pathOf('uninstall.sh');
    return GLib.file_test(path, GLib.FileTest.IS_EXECUTABLE) ? path : null;
}

/**
 * Runs the script and resolves to true when it went well.
 *
 * GNOME closes this window's whole group of processes together with it, so the
 * script gets a place of its own where nobody ends it halfway.
 */
export function uninstall(path) {
    const systemd = GLib.build_filenamev([GLib.get_user_runtime_dir(), 'systemd', 'private']);
    const own = GLib.file_test(systemd, GLib.FileTest.EXISTS)
        ? ['systemd-run', '--user', '--quiet', '--collect', '--wait', ...environment()]
        : ['setsid', '--wait'];

    return new Promise(resolve => {
        const process = Gio.Subprocess.new([...own, path], Gio.SubprocessFlags.NONE);
        process.wait_check_async(null, (_process, result) => {
            try {
                resolve(process.wait_check_finish(result));
            } catch (e) {
                logError(e, 'Screenlob could not be removed');
                resolve(false);
            }
        });
    });
}

/** What the script looks at, in case systemd has not heard of it. */
function environment() {
    return ['XDG_DATA_HOME', 'XDG_STATE_HOME', 'XDG_CONFIG_HOME', 'DBUS_SESSION_BUS_ADDRESS']
        .filter(name => GLib.getenv(name))
        .map(name => `--setenv=${name}=${GLib.getenv(name)}`);
}
