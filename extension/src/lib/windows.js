// SPDX-License-Identifier: GPL-3.0-or-later
// What the Shell knows about windows and monitors, and the engine cannot.

import Meta from 'gi://Meta';
import Shell from 'gi://Shell';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

/** Open windows of all workspaces, the most recently used first. */
export function openWindows() {
    const tracker = Shell.WindowTracker.get_default();
    return global.display.get_tab_list(Meta.TabList.NORMAL_ALL, null).map(window => {
        const app = tracker.get_window_app(window);
        return {
            id: window.get_id(),
            title: window.get_title() ?? app?.get_name() ?? '',
            appName: app?.get_name() ?? '',
            icon: app?.get_icon() ?? null,
        };
    });
}

export function windowExists(id) {
    return openWindows().some(window => window.id === id);
}

/** The connector, such as eDP-1, of the monitor that has the top bar. */
export function primaryConnector() {
    const manager = global.backend.get_monitor_manager();
    const logical = manager.get_logical_monitors()
        .find(monitor => monitor.get_number() === Main.layoutManager.primaryIndex);
    return logical?.get_monitors()[0]?.get_connector() ?? '';
}
