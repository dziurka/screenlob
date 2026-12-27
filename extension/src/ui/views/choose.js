// SPDX-License-Identifier: GPL-3.0-only
// What to show on the TV, which window, and how to reach the TV.

import {gettext as _} from 'resource:///org/gnome/shell/extensions/extension.js';
import {CheckBox} from 'resource:///org/gnome/shell/ui/checkBox.js';

import {isPurpose, purposeChoices, wayChoices} from '../../lib/connections.js';
import {Mode} from '../../lib/constants.js';
import {openWindows} from '../../lib/windows.js';
import {chosenIcon, modeIcon, windowIcon} from '../icons.js';
import {modeName} from '../texts.js';
import {button, paragraph, Row, ScrollingList, View} from '../widgets.js';

export class ModeView extends View {
    /**
     * @param {boolean} remember - whether the box starts ticked
     * @param {object} callbacks - onPick(mode, remember) and onBack()
     */
    constructor(remember, {onPick, onBack}) {
        super();

        const descriptions = {
            [Mode.DESKTOP]: _('An empty screen to drag windows to'),
            [Mode.MIRROR]: _('The same as on the computer'),
            [Mode.WINDOW]: _('Everything else stays private'),
        };
        for (const mode of Object.values(Mode)) {
            this.addMenuItem(new Row({
                icon: modeIcon(mode),
                title: modeName(mode),
                subtitle: descriptions[mode],
                onClick: () => onPick(mode, this._remember.checked),
            }));
        }

        this._remember = this.add(new CheckBox(_('Remember my choice')));
        this._remember.add_style_class_name('screenlob-remember');
        this._remember.checked = remember;

        this.add(button(_('Back'), onBack));
    }
}

export class WindowView extends View {
    /** @param {object} callbacks - onPick(windowId) and onBack() */
    constructor({onPick, onBack}) {
        super();

        const windows = openWindows();
        if (windows.length === 0)
            this.add(paragraph(_('No windows are open. Open one and come back here.')));

        const list = new ScrollingList();
        list.actor.visible = windows.length > 0;
        this.addMenuItem(list);
        for (const window of windows) {
            list.addMenuItem(new Row({
                icon: window.icon ?? windowIcon(),
                title: window.title,
                subtitle: window.appName === window.title ? '' : window.appName,
                onClick: () => onPick(window.id),
            }));
        }

        this.add(button(_('Back'), onBack));
    }
}

/** What the running cast is for. The engine picks the connection that suits it. */
export class PurposeView extends View {
    /** @param {object} callbacks - onPick(purpose), onManual() and onBack() */
    constructor(caster, {onPick, onManual, onBack}) {
        super();
        this._caster = caster;
        this._rows = new Map();

        for (const [purpose, name, description] of purposeChoices(_)) {
            this._rows.set(purpose, new Row({
                icon: chosenIcon(),
                title: name,
                subtitle: description,
                onClick: () => onPick(purpose),
            }));
        }
        this._manual = new Row({
            icon: chosenIcon(),
            // Translators: Next to “Work” and “Film”: the user decides how to connect
            title: _('Manual'),
            subtitle: _('Choose the connection yourself'),
            onClick: onManual,
        });
        [...this._rows.values(), this._manual].forEach(row => this.addMenuItem(row));

        this.add(button(_('Back'), onBack));
        this.update();
    }

    update() {
        const {choice} = this._caster;
        this._rows.forEach((row, purpose) => row.setChosen(purpose === choice));
        this._manual.setChosen(!isPurpose(choice));
    }
}

/** The ways to reach the TV that is casting. */
export class ConnectionView extends View {
    /** @param {object} callbacks - onPick(way) and onBack() */
    constructor(caster, {onPick, onBack}) {
        super();
        this._caster = caster;
        this._rows = new Map();

        this.add(paragraph(_('Same TV, another way to send the picture.')));
        for (const [way, name, description] of wayChoices(_)) {
            const row = new Row({
                icon: chosenIcon(),
                title: name,
                subtitle: description,
                onClick: () => onPick(way),
            });
            this.addMenuItem(row);
            this._rows.set(way, row);
        }

        this.add(button(_('Back'), onBack));
        this.update();
    }

    update() {
        const {state, ways} = this._caster;
        for (const [way, row] of this._rows) {
            row.visible = ways.includes(way);
            // In use, whoever has picked it.
            row.setChosen(way === state.protocol);
        }
    }
}
