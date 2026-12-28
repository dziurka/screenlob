// SPDX-License-Identifier: GPL-3.0-only
// The controls while the picture is on the TV.

import Clutter from 'gi://Clutter';
import St from 'gi://St';

import {gettext as _} from 'resource:///org/gnome/shell/extensions/extension.js';

import {choiceName, isPurpose} from '../../lib/connections.js';
import {Mode} from '../../lib/constants.js';
import {connectionIcon, modeIcon, notificationsIcon, soundIcon} from '../icons.js';
import {failedChangeText, modeName, protocolName, qualityText} from '../texts.js';
import {button, buttonRow, paragraph, Row, View} from '../widgets.js';

export class CastingView extends View {
    /** @param {object} callbacks - onMode(mode), onConnection() and onStop() */
    constructor(caster, muter, {onMode, onConnection, onStop}) {
        super();
        this._caster = caster;
        this._muter = muter;

        const shortNames = {
            // Translators: Short name on a narrow button: an extra desktop on the TV
            [Mode.DESKTOP]: _('Desktop'),
            // Translators: Short name on a narrow button: a copy of the computer screen on the TV. A noun
            [Mode.MIRROR]: _('Copy'),
            // Translators: Short name on a narrow button: one window on the TV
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
        this._suggestion = this.add(paragraph());
        // Translators: Button: try the other connection that was just suggested
        this._try = button(_('Try'), () => this._caster.trySuggestion(), 'default');
        // Translators: Button: remember the connection that was just tried, or stay with the one in use
        this._keep = button(_('Keep'), () => this._caster.keepConnection());
        this._leave = button(_('Back'), () => this._caster.leaveTrial());
        this._answers = this.add(buttonRow(this._try, this._keep, this._leave));

        this._quality = this.add(paragraph());
        this._notice = this.add(paragraph());

        this.add(button(_('Stop Casting'), onStop, 'screenlob-stop'));
        this.update();
    }

    update() {
        const {mode} = this._caster.state;
        for (const [name, actor] of this._modeButtons) {
            actor.checked = name === mode;
            // The Shell's accent color for the chosen one.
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
            explanation = _('Not available with this connection');
        else if (soundRefused)
            explanation = _('The TV refused. Click to try again');

        this._sound.setIcon(soundIcon(onComputer ? 'computer' : 'tv'));
        this._sound.setTexts(
            // Translators: Where the sound plays now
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
        const {changeFailed, choice, hasChoice, onTrial, receiver, state, suggestion} = this._caster;
        this._connection.visible = hasChoice;
        this._connection.setTexts(choiceName(_, choice), _('Click to change'));
        this._connection.setNote(isPurpose(choice) && state.protocol
            ? `(${protocolName(state.protocol)})` : '');

        this._notice.visible = changeFailed;
        if (changeFailed)
            this._notice.text = failedChangeText(state, choice, receiver);

        this._suggestion.visible = this._answers.visible = onTrial || !!suggestion;
        this._try.visible = !onTrial;
        this._leave.visible = onTrial;
        this._suggestion.text = onTrial
            ? _('Same TV, another way to send the picture.')
            // Translators: %s is another way to send the picture, such as “AirPlay”
            : _('Is the picture falling behind? Try connecting through %s.')
                .format(protocolName(suggestion));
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
