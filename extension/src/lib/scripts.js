// SPDX-License-Identifier: GPL-3.0-only
// Runs what install.sh has left on this computer. Used by the menu and by the
// preferences, so it must not import anything from GNOME Shell or GTK.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import {pathOf, readText} from './installed.js';

/** What the scripts look at, in case systemd has not heard of it. */
const PASSED_ON = [
    'XDG_DATA_HOME', 'XDG_STATE_HOME', 'XDG_CONFIG_HOME', 'DBUS_SESSION_BUS_ADDRESS',
    'SCREENLOB_RELEASES',
];

/**
 * Where the script is, or null: somebody who got Screenlob in another way has
 * none of them.
 */
export function installedScript(name) {
    const path = pathOf(name);
    return GLib.file_test(path, GLib.FileTest.IS_EXECUTABLE) ? path : null;
}

/**
 * Runs a script and waits for its end.
 *
 * GNOME can end us together with every process we have started, so the script
 * gets a place of its own where nobody ends it halfway. For the same reason it
 * writes to a file and not to us.
 *
 * @param {string} path
 * @returns {Promise<{ok: boolean, problem: string}>} the last line of what it
 *     complained about
 */
export async function runScript(path) {
    const runtime = GLib.get_user_runtime_dir();
    const log = GLib.build_filenamev([runtime, `screenlob-${GLib.path_get_basename(path)}.log`]);
    const launcher = new Gio.SubprocessLauncher({flags: Gio.SubprocessFlags.STDOUT_SILENCE});
    let command = ['setsid', '--wait', path];
    if (GLib.file_test(GLib.build_filenamev([runtime, 'systemd', 'private']), GLib.FileTest.EXISTS)) {
        command = ['systemd-run', '--user', '--quiet', '--collect', '--wait',
            '--property=StandardOutput=null', `--property=StandardError=truncate:${log}`,
            ...environment(), path];
    } else {
        launcher.set_stderr_file_path(log);
    }

    const ok = await new Promise(resolve => {
        try {
            launcher.spawnv(command).wait_check_async(null, (process, result) => {
                try {
                    resolve(process.wait_check_finish(result));
                } catch {
                    resolve(false);
                }
            });
        } catch (e) {
            logError(e, `Screenlob could not run ${path}`);
            resolve(false);
        }
    });
    const problem = (await readText(log)).split('\n').at(-1).trim();
    GLib.unlink(log);
    return {ok, problem};
}

function environment() {
    return PASSED_ON.filter(name => GLib.getenv(name))
        .map(name => `--setenv=${name}=${GLib.getenv(name)}`);
}
