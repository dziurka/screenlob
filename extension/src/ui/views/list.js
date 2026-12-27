// SPDX-License-Identifier: GPL-3.0-only
// The TVs that were found, one row each.

import {gettext as _} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';

import {tvIcon} from '../icons.js';
import {modeName} from '../texts.js';
import {button, Loader, paragraph, Row, ScrollingList, View} from '../widgets.js';

export class ListView extends View {
    constructor(caster, {onPick, onSettings}) {
        super();
        this._caster = caster;
        this._onPick = onPick;
        this._rows = new Map();

        this._problem = this.add(paragraph('', 'screenlob-text screenlob-problem'));
        this._copy = this.add(button(_('Copy TV Details'), () => this._copyDetails()));
        this._loader = this.add(new Loader({text: _('Looking for TVs…')}));
        this._hint = this.add(paragraph(
            _('Make sure the TV is on and on the same network as this computer.')));

        this._list = new ScrollingList();
        this.addMenuItem(this._list);
        this.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());
        this.addAction(_('Casting Settings'), onSettings);

        this.update();
    }

    update({problem = '', onCopyDetails = null} = {}) {
        this._problem.text = problem;
        this._problem.visible = problem !== '';
        if (!this._onCopyDetails !== !onCopyDetails)
            this._copy.label = _('Copy TV Details');
        this._onCopyDetails = onCopyDetails;
        this._copy.visible = !!onCopyDetails;

        const {devices} = this._caster.engine;
        this._loader.visible = devices.length === 0;
        this._hint.visible = devices.length === 0;
        this._list.actor.visible = devices.length > 0;

        // Rows are kept, so the one under the pointer does not blink.
        const ids = new Set(devices.map(tv => tv.id));
        for (const [id, row] of this._rows) {
            if (!ids.has(id)) {
                row.destroy();
                this._rows.delete(id);
            }
        }
        devices.forEach((tv, position) => {
            let row = this._rows.get(tv.id);
            if (!row) {
                row = new Row({icon: tvIcon(), onClick: () => this._onPick(tv.id)});
                this._list.addMenuItem(row, position);
                this._rows.set(tv.id, row);
            }
            row.setTexts(tv.name, this._describe(tv));
        });
    }

    async _copyDetails() {
        await this._onCopyDetails();
        // The menu may have moved on in the meantime.
        if (this._copy)
            // Translators: The details of the TV are in the clipboard now
            this._copy.label = _('Copied');
    }

    destroy() {
        this._copy = null;
        super.destroy();
    }

    _describe(tv) {
        const mode = this._caster.modeFor(tv.id);
        // Translators: %s is what the TV shows, such as “Extra desktop”
        const remembered = mode ? _('Remembered: %s').format(modeName(mode)) : '';
        if (/^Apple ?TV/.test(tv.model)) {
            // Translators: Under the name of a TV: this kind may not work well yet
            return [remembered, _('Experimental')].filter(text => text).join(' · ');
        }
        if (remembered)
            return remembered;
        const protocols = Object.values(tv.protocols);
        if (protocols.length && protocols.every(protocol => protocol.needs_pairing))
            return _('Will ask for a PIN the first time');
        // Translators: Under the name of a TV: one click and it can be used
        return _('Ready');
    }
}
