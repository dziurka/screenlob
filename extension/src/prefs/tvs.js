// SPDX-License-Identifier: GPL-3.0-or-later
// What each remembered TV shows, and a way to forget it.

import Adw from 'gi://Adw';
import Gtk from 'gi://Gtk';

import {gettext as _} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

import {ASK, Mode} from '../lib/constants.js';
import {forgetTv, rememberedTvs, rememberTv} from '../lib/memory.js';
import {choiceRow} from './choiceRow.js';

const MODES = [Mode.DESKTOP, Mode.MIRROR, Mode.WINDOW, ASK];

export class RememberedTvs {
    constructor(settings) {
        this._settings = settings;
        this._rows = new Map();
        this.group = new Adw.PreferencesGroup({
            title: _('Remembered TVs'),
            description: _('What one click on the TV shows'),
        });
        this._emptyRow = new Adw.ActionRow({
            title: _('None yet'),
            subtitle: _('A TV appears here when you cast to it with “Remember my choice” on'),
        });
        this.group.add(this._emptyRow);

        // The menu can remember another TV while this window is open.
        this._changedId = settings.connect('changed::remembered-tvs', () => this._sync());
        this._sync();
    }

    disconnect() {
        if (this._changedId)
            this._settings.disconnect(this._changedId);
        this._changedId = 0;
    }

    /** Touches only the rows that are different now. */
    _sync() {
        const tvs = rememberedTvs(this._settings);
        for (const tv of tvs) {
            if (this._rows.has(tv.id)) {
                this._rows.get(tv.id).selected = Math.max(0, MODES.indexOf(tv.mode));
            } else {
                const row = this._tvRow(tv);
                this._rows.set(tv.id, row);
                this.group.add(row);
            }
        }
        // Forgotten ones are only hidden: GTK complains about a drop-down list
        // that is destroyed right after it was used.
        const ids = tvs.map(tv => tv.id);
        this._rows.forEach((row, id) => (row.visible = ids.includes(id)));
        this._emptyRow.visible = tvs.length === 0;
    }

    _tvRow(tv) {
        const names = {
            [Mode.DESKTOP]: _('Extra desktop'),
            [Mode.MIRROR]: _('Copy of the screen'),
            [Mode.WINDOW]: _('One window'),
            [ASK]: _('Ask every time'),
        };
        const row = choiceRow({
            title: tv.name,
            choices: MODES.map(mode => [mode, names[mode]]),
            value: tv.mode,
            onChanged: mode => rememberTv(this._settings, tv, mode),
        });
        row.add_prefix(new Gtk.Image({icon_name: 'tv-symbolic'}));

        const forget = new Gtk.Button({
            icon_name: 'user-trash-symbolic',
            tooltip_text: _('Forget This TV'),
            valign: Gtk.Align.CENTER,
            css_classes: ['flat'],
        });
        forget.connect('clicked', () => forgetTv(this._settings, tv.id));
        row.add_suffix(forget);
        return row;
    }
}
