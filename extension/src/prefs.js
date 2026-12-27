// SPDX-License-Identifier: GPL-3.0-only
// The preferences window. It runs in its own process, not in the Shell.

import Adw from 'gi://Adw';
import Gdk from 'gi://Gdk';
import Gtk from 'gi://Gtk';

import {ExtensionPreferences} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

import {moveOldChoice} from './lib/connections.js';
import {rememberedTvs} from './lib/memory.js';
import {aboutGroup} from './prefs/about.js';
import {advancedGroup} from './prefs/advanced.js';
import {desktopGroup} from './prefs/desktop.js';
import {privacyGroup} from './prefs/privacy.js';
import {RememberedTvs} from './prefs/tvs.js';

export default class ScreenlobPreferences extends ExtensionPreferences {
    async fillPreferencesWindow(window) {
        Gtk.IconTheme.get_for_display(Gdk.Display.get_default())
            .add_search_path(this.dir.get_child('icons').get_path());

        const settings = this.getSettings();
        moveOldChoice(settings, rememberedTvs(settings).map(tv => tv.id));
        const tvs = new RememberedTvs(settings);

        const page = new Adw.PreferencesPage();
        page.add(tvs.group);
        page.add(desktopGroup(settings));
        page.add(privacyGroup(settings));
        page.add(advancedGroup(settings));
        page.add(aboutGroup(this.metadata, window));
        window.add(page);

        window.connect('close-request', () => {
            tvs.disconnect();
            return false;
        });
    }
}
