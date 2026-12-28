// SPDX-License-Identifier: GPL-3.0-only
// Opens the preferences of the build that runs, or else of one that "current" names.
// Like extension.js next to it, this must not need any change.

import {ExtensionPreferences} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

const NAME = /^\d[\w.+~-]*$/;

const read = file => new TextDecoder().decode(file.load_contents(null)[1]);

export default class ScreenlobPreferencesLoader extends ExtensionPreferences {
    async fillPreferencesWindow(window) {
        const names = new Set([...this._names('running'), ...this._names('current')]);
        let problem = new Error('No build of Screenlob is installed. Install it again.');
        for (const name of names) {
            if (!this._build(name).query_exists(null))
                continue;
            let build;
            try {
                // The next one is only for when this one does not work.
                // eslint-disable-next-line no-await-in-loop
                build = await this._load(name);
            } catch (e) {
                logError(e, `The preferences of Screenlob ${name} do not start`);
                problem = e;
                continue;
            }
            return build.fillPreferencesWindow(window);
        }
        throw problem;
    }

    _build(name) {
        return this.dir.get_child('v').get_child(name);
    }

    /** The first word of every line, as in extension.js. */
    _names(file) {
        try {
            return read(this.dir.get_child(file)).split('\n')
                .map(line => line.trim().split(/\s/)[0]).filter(name => NAME.test(name));
        } catch {
            return [];
        }
    }

    async _load(name) {
        const dir = this._build(name);
        const metadata = JSON.parse(read(dir.get_child('metadata.json')));
        const {default: Build} = await import(dir.get_child('prefs.js').get_uri());
        return new Build({...metadata, dir, path: dir.get_path()});
    }
}
