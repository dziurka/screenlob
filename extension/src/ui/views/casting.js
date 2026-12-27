// SPDX-License-Identifier: GPL-3.0-only
// The controls while the picture is on the TV.

import Clutter from 'gi://Clutter';
import St from 'gi://St';

import {gettext as _} from 'resource:///org/gnome/shell/extensions/extension.js';

import {Mode} from '../../lib/constants.js';
import {connectionIcon, modeIcon, notificationsIcon, soundIcon} from '../icons.js';
import {endingText, modeName, protocolName, qualityText} from '../texts.js';
import {button, buttonRow, paragraph, Row, View} from '../widgets.js';

export class CastingView extends View {
    /** @param {object} callbacks - onMode(mode), onConnection() and onStop() */
    constructor(caster, muter, {onMode, onConnection, onStop}) {
        super();
        this._caster = caster;
        this._muter = muter;

        const shortNames = {
            [Mode.DESKTOP]: _('Desktop'),
            [Mode.MIRROR]: _('Copy'),
            [Mode.WINDOW]: _('Window'),
        };
        this._modeButtons = new Map(Object.values(Mode).map(mode =>
            [mode, this._modeButton(mode, shortNames[mode], onMode)]));
        this.add(buttonRow(...this._modeButtons.values()));

        this._problem = this.add(paragraph(
            _('That did not work. Try again.'), 'screenlob-text screenlob-problem'));

        this._sound = new Row({onClick: () => this._switchSound()});
        this.addMenuItem(this._sound);
        this._notifications = new Row({onClick: () => this._muter.toggle()});
        this.addMenuItem(this._notifications);

        this._connection = new Row({
            icon: connectionIcon(),
            wrap: true,
            onClick: onConnection,
        });
        this.addMenuItem(this._connection);

        this._quality = this.add(paragraph());

        this.add(button(_('Stop Casting'), onStop, 'screenlob-stop'));
        this.update();
    }

    update() {
        const {mode} = this._caster.state;
        for (const [name, actor] of this._modeButtons) {
            actor.checked = name === mode;
            // The Shell's accent colour for the chosen one.
            if (actor.checked)
                actor.add_style_class_name('default');
            else
                actor.remove_style_class_name('default');
        }
        this._problem.visible = this._caster.refused;
        this._updateSound();
        this._updateNotifications(mode);
        this._updateConnection();
        this.updateQuality();
    }

    updateQuality() {
        this._quality.visible = this._caster.showsQuality;
        if (this._quality.visible)
            this._quality.text = qualityText(this._caster.engine.quality);
    }

    _modeButton(mode, shortName, onMode) {
        const content = new St.BoxLayout({
            style_class: 'screenlob-mode-content',
            orientation: Clutter.Orientation.VERTICAL,
            x_align: Clutter.ActorAlign.CENTER,
        });
        content.add_child(new St.Icon({
            gicon: modeIcon(mode),
            style_class: 'popup-menu-icon',
            x_align: Clutter.ActorAlign.CENTER,
        }));
        content.add_child(new St.Label({text: shortName}));

        const actor = new St.Button({
            style_class: 'button screenlob-mode',
            child: content,
            can_focus: true,
            x_expand: true,
            accessible_name: modeName(mode),
        });
        actor.connect('clicked', () => onMode(mode));
        return actor;
    }

    _updateSound() {
        const {sound} = this._caster.state;
        const {hasSound, soundRefused} = this._caster;
        const onComputer = !hasSound || sound === 'computer';

        let explanation = _('Click to switch');
        if (!hasSound)
            explanation = _('This way of connecting sends the picture only');
        else if (soundRefused)
            explanation = _('The TV refused it. Click to try again');

        this._sound.setIcon(soundIcon(onComputer ? 'computer' : 'tv'));
        this._sound.setTexts(
            onComputer ? _('Sound: computer') : _('Sound: TV'),
            explanation);
        this._sound.setSensitive(hasSound);
    }

    _switchSound() {
        // Also when the TV has refused it: then this asks once more.
        const next = this._caster.state.sound === 'computer' ? 'tv' : 'computer';
        this._caster.setSound(next);
    }

    _updateConnection() {
        const {engine, state, chosenProtocol, currentTv, receiver} = this._caster;
        const used = protocolName(state.protocol);
        const automatic = used
            ? _('Automatic (%s)').format(used) : _('Automatic');

        const failure = [_('%s did not work, back to %s').format(
            protocolName(state.protocolFailed), used)];
        if (state.protocolFailedReason) {
            failure.push(endingText(state.protocolFailedReason,
                {tvName: currentTv?.name ?? '', receiver}));
        }

        this._connection.visible = engine.canSetProtocol;
        this._connection.setTexts(
            _('Connection: %s').format(
                chosenProtocol ? protocolName(chosenProtocol) : automatic),
            state.protocolFailed ? failure.join('\n') : _('Click to change'));
    }

    _updateNotifications(mode) {
        const {muted, mutedByUser} = this._muter;
        this._notifications.visible = mode === Mode.MIRROR;
        this._notifications.setIcon(notificationsIcon(muted));
        this._notifications.setTexts(
            muted ? _('Notifications: muted') : _('Notifications: on'),
            mutedByUser
                ? _('Do Not Disturb is on')
                : _('Click to switch'));
        this._notifications.setSensitive(!mutedByUser);
    }
}
