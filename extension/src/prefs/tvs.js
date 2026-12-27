// SPDX-License-Identifier: GPL-3.0-only
// What each remembered TV shows and how, and a way to forget it.

import Adw from 'gi://Adw';
import Gtk from 'gi://Gtk';

import {gettext as _} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

import {
    choiceInForce, choiceName, connectionOf, noteConnection, purposeChoices, wayChoices,
} from '../lib/connections.js';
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

        // The menu can change them while this window is open.
        this._changedIds = ['remembered-tvs', 'tv-connections'].map(key =>
            settings.connect(`changed::${key}`, () => this._sync()));
        this._sync();
    }

    disconnect() {
        this._changedIds.splice(0).forEach(id => this._settings.disconnect(id));
    }

    /** Touches only the rows that are different now. */
    _sync() {
        const tvs = rememberedTvs(this._settings);
        for (const tv of tvs) {
            if (!this._rows.has(tv.id)) {
                const row = new TvRow(this._settings, tv);
                this._rows.set(tv.id, row);
                this.group.add(row.widget);
            }
            this._rows.get(tv.id).show(tv);
        }
        // Forgotten ones are only hidden: GTK complains about a drop-down list
        // that is destroyed right after it was used.
        const ids = tvs.map(tv => tv.id);
        this._rows.forEach((row, id) => (row.widget.visible = ids.includes(id)));
        this._emptyRow.visible = tvs.length === 0;
    }
}

class TvRow {
    constructor(settings, tv) {
        this._settings = settings;
        this._tv = tv;
        this._ways = null;
        this._connection = null;

        this.widget = new Adw.ExpanderRow({title: tv.name, use_markup: false});
        this.widget.add_prefix(new Gtk.Image({icon_name: 'tv-symbolic'}));
        const forget = new Gtk.Button({
            icon_name: 'user-trash-symbolic',
            tooltip_text: _('Forget This TV'),
            valign: Gtk.Align.CENTER,
            css_classes: ['flat'],
        });
        forget.connect('clicked', () => forgetTv(settings, tv.id));
        this.widget.add_suffix(forget);

        this._modeNames = {
            [Mode.DESKTOP]: _('Extra desktop'),
            [Mode.MIRROR]: _('Copy of the screen'),
            [Mode.WINDOW]: _('One window'),
            [ASK]: _('Ask every time'),
        };
        this._mode = choiceRow({
            title: _('What to show?'),
            choices: MODES.map(mode => [mode, this._modeNames[mode]]),
            value: tv.mode,
            onChanged: mode => rememberTv(settings, this._tv, mode),
        });
        this.widget.add_row(this._mode);
    }

    show(tv) {
        this._tv = tv;
        this._mode.selected = Math.max(0, MODES.indexOf(tv.mode));

        const connection = connectionOf(this._settings, tv.id);
        const choice = choiceInForce(connection);
        if (this._ways !== connection.ways.join()) {
            this._ways = connection.ways.join();
            this._replaceConnection(connection.ways, choice);
        }
        if (this._connection)
            this._connection.selected = this._choices.indexOf(choice);

        const parts = [this._modeNames[tv.mode] ?? ''];
        if (this._connection)
            parts.push(choiceName(_, choice));
        this.widget.subtitle = parts.join(' · ');
    }

    /** A TV with one way, or one we know nothing about, has no such row. */
    _replaceConnection(ways, choice) {
        if (this._connection)
            this._connection.visible = false;
        this._connection = null;
        if (ways.length < 2)
            return;

        const choices = [
            ...purposeChoices(_),
            ...wayChoices(_).filter(([way]) => ways.includes(way))
                .map(([way, , description]) => [way, choiceName(_, way), description]),
        ];
        this._choices = choices.map(([key]) => key);
        this._connection = choiceRow({
            title: _('What are you casting?'),
            choices,
            value: choice,
            onChanged: value => {
                if (value !== choiceInForce(connectionOf(this._settings, this._tv.id)))
                    noteConnection(this._settings, this._tv.id, {choice: value});
            },
        });
        this.widget.add_row(this._connection);
    }
}
