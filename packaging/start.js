// SPDX-License-Identifier: GPL-3.0-only
// Shows the Screenlob button right after the first installation, without a new login.
// GNOME looks for new extensions only at login, so install.sh asks people to run this
// in GNOME's own console. It is not used again after that.

import Gio from 'gi://Gio';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {ExtensionState, ExtensionType} from 'resource:///org/gnome/shell/misc/extensionUtils.js';

const UUID = 'screenlob@dziurka.github.io';
/** Long enough to read the answer. */
const READ_MS = 1500;

/** Returns what the console shows as the answer. */
export async function start() {
    const manager = Main.extensionManager;
    if (!manager.lookup(UUID)) {
        const dir = Gio.File.new_for_path(`${global.userdatadir}/extensions/${UUID}`);
        await manager.loadExtension(
            manager.createExtensionObject(UUID, dir, ExtensionType.PER_USER));
    }
    if (manager.lookup(UUID).state !== ExtensionState.ACTIVE)
        return 'Screenlob did not start. Press Esc, then log out and back in.';

    setTimeout(() => {
        Main.lookingGlass?.close();
        Main.panel.statusArea.quickSettings.menu.open();
    }, READ_MS);
    return 'Screenlob is ready. The menu opens now.';
}
