// SPDX-License-Identifier: GPL-3.0-only
// The button in Quick Settings and the label in the top bar.

import Clutter from 'gi://Clutter';
import GObject from 'gi://GObject';
import Pango from 'gi://Pango';
import St from 'gi://St';

import {gettext as _} from 'resource:///org/gnome/shell/extensions/extension.js';
import {QuickMenuToggle, SystemIndicator} from 'resource:///org/gnome/shell/ui/quickSettings.js';

import {CastMenu} from './menu.js';
import {stateIcon} from './icons.js';
import {modeName} from './texts.js';
import {typeName} from './types.js';

export const CastTile = GObject.registerClass({
    GTypeName: typeName('Tile'),
}, class ScreenlobTile extends QuickMenuToggle {
    _init(caster, muter, actions) {
        super._init({
            // Translators: The name of the button in Quick Settings: show the screen on a TV. A verb
            title: _('Cast'),
            menuButtonAccessibleName: _('Choose a TV'),
        });
        this._caster = caster;
        this.castMenu = new CastMenu(this.menu, caster, muter, actions);
        this.connect('clicked', () => this._onClicked());
        this.sync();
    }

    sync() {
        const {state, active, currentTv} = this._caster;
        const subtitles = {
            connecting: _('Connecting…'),
            needs_pin: _('Enter the PIN'),
            reconnecting: _('Reconnecting…'),
            casting: currentTv?.name,
        };
        this.set({
            checked: active,
            gicon: stateIcon(state),
            // When off, the TV that one click would start, if it is there.
            // Translators: Nothing is being cast; under “Cast” in Quick Settings
            subtitle: subtitles[state.state] ?? this._oneClickTv?.name ?? _('Off'),
        });
        this.castMenu.sync();
    }

    /** The menu is a separate actor and does not go away with the tile. */
    destroyWithMenu() {
        this.castMenu.destroy();
        this.menu.destroy();
        this.destroy();
    }

    get _oneClickTv() {
        const last = this._caster.currentTv;
        const tv = last && this._caster.findTv(last.id);
        return tv && this._caster.modeFor(tv.id) ? tv : null;
    }

    _onClicked() {
        // The menu opens in every case, to show what is going on. A TV that is
        // not found yet has to be picked there: nothing starts by itself later.
        this.menu.open();
        const tv = this._oneClickTv;
        if (tv && !this._caster.active)
            this.castMenu.pick(tv);
    }
});

export const CastIndicator = GObject.registerClass({
    GTypeName: typeName('Indicator'),
}, class ScreenlobIndicator extends SystemIndicator {
    _init(caster) {
        super._init();
        this._caster = caster;
        this._icon = this._addIndicator();
        this._label = new St.Label({
            style_class: 'screenlob-indicator-label',
            y_expand: true,
            y_align: Clutter.ActorAlign.CENTER,
        });
        this._label.clutter_text.ellipsize = Pango.EllipsizeMode.END;
        this.add_child(this._label);
        this.sync();
    }

    sync() {
        const {state, active, currentTv} = this._caster;
        const texts = {
            connecting: _('Connecting…'),
            needs_pin: _('Enter the PIN'),
            reconnecting: _('Reconnecting…'),
        };
        this._icon.gicon = stateIcon(state);
        this._icon.accessible_name = modeName(state.mode);
        this._label.text = texts[state.state] ?? currentTv?.name ?? '';
        this._label.visible = active;
        this._icon.visible = active;
    }
});
