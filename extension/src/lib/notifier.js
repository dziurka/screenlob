// SPDX-License-Identifier: GPL-3.0-only
// Notifications, one at a time: that a cast has ended, or about an update.

import * as MessageTray from 'resource:///org/gnome/shell/ui/messageTray.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

export class Notifier {
    /**
     * @param {string} appName
     * @param {Gio.Icon} icon
     */
    constructor(appName, icon) {
        this._appName = appName;
        this._icon = icon;
        this._source = null;
    }

    /**
     * @param {object} params
     * @param {string} params.title
     * @param {string} [params.body]
     * @param {Array[]} [params.buttons] - a label and what it does
     */
    show({title, body = '', buttons = []}) {
        // Never two at once.
        this.clear();

        this._source = new MessageTray.Source({title: this._appName, icon: this._icon});
        this._source.connect('destroy', () => (this._source = null));
        Main.messageTray.add(this._source);

        const notification = new MessageTray.Notification({
            source: this._source,
            title,
            body,
        });
        buttons.forEach(([label, action]) => notification.addAction(label, action));
        this._source.addNotification(notification);
    }

    clear() {
        this._source?.destroy();
    }
}

