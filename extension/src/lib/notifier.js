// SPDX-License-Identifier: GPL-3.0-or-later
// One notification when a cast ends without the user asking for it.

import * as MessageTray from 'resource:///org/gnome/shell/ui/messageTray.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {gettext as _} from 'resource:///org/gnome/shell/extensions/extension.js';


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
     * @param {string} body
     * @param {Function|null} startAgain - adds a button when given
     */
    castEnded(body, startAgain) {
        // Never two at once.
        this.clear();

        this._source = new MessageTray.Source({title: this._appName, icon: this._icon});
        this._source.connect('destroy', () => (this._source = null));
        Main.messageTray.add(this._source);

        const notification = new MessageTray.Notification({
            source: this._source,
            title: _('Casting has ended'),
            body,
        });
        if (startAgain)
            notification.addAction(_('Connect Again'), startAgain);
        this._source.addNotification(notification);
    }

    clear() {
        this._source?.destroy();
    }
}

