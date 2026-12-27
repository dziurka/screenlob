// SPDX-License-Identifier: GPL-3.0-only
// The screens before the picture is on the TV, or after it was lost.

import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import St from 'gi://St';

import {gettext as _, ngettext} from 'resource:///org/gnome/shell/extensions/extension.js';
import {BarLevel} from 'resource:///org/gnome/shell/ui/barLevel.js';

import {Mode} from '../../lib/constants.js';
import {healthText, stepText} from '../texts.js';
import {button, buttonRow, Loader, paragraph, View} from '../widgets.js';

const PIN_LENGTH = 4;
// How long the engine tries to get the TV back, for the bar only.
const RECONNECT_SECONDS = 30;

export class ConnectingView extends View {
    constructor(caster, {onStop}) {
        super();
        this._caster = caster;
        this._loader = this.add(new Loader());
        // In the middle of a cast this ends more than the connecting.
        this.add(button(caster.switching ? _('Stop Casting') : _('Cancel'), onStop));
        this.update();
    }

    update() {
        this._loader.text = stepText(this._caster.state.step) ?? _('Connecting…');
    }
}

export class PinView extends View {
    constructor(caster, {onCancel}) {
        super();
        this._caster = caster;

        this.add(paragraph(
            _('The TV is showing four digits. You only have to type them once.')));

        this._entry = this.add(new St.Entry({
            style_class: 'screenlob-pin',
            hint_text: '0000',
            can_focus: true,
            x_expand: true,
            accessible_name: _('PIN from the TV'),
            input_purpose: Clutter.InputContentPurpose.DIGITS,
        }));
        this._entry.clutter_text.set({
            x_align: Clutter.ActorAlign.CENTER,
            max_length: PIN_LENGTH,
        });
        this._entry.clutter_text.connect('text-changed', () => this._onTyped());

        this._problem = this.add(paragraph('', 'screenlob-text screenlob-problem'));
        this.add(button(_('Cancel'), onCancel));

        this._sending = false;
        this.update();
    }

    get initialFocus() {
        return this._entry;
    }

    update() {
        // The engine keeps the old state until it has checked the digits, so
        // an update that arrives while we are sending says nothing new.
        if (!this._sending)
            this._showProblem(this._caster.state.reason === 'wrong_pin');
    }

    _showProblem(wrong) {
        this._problem.text = wrong ? _('That is not the right PIN. Try again.') : '';
        this._problem.visible = wrong;
    }

    _onTyped() {
        const digits = this._entry.text.replace(/\D/g, '');
        if (digits !== this._entry.text) {
            this._entry.text = digits;
            return;
        }
        if (digits.length === PIN_LENGTH && !this._sending)
            this._send(digits);
    }

    async _send(digits) {
        this._sending = true;
        await this._caster.engine.submitPin(digits);
        this._sending = false;
        // The answer may have replaced this screen in the meantime.
        if (!this._entry)
            return;
        this._entry.text = '';
        this.update();
    }

    destroy() {
        this._entry = null;
        super.destroy();
    }
}

export class ReconnectingView extends View {
    constructor(caster, {onRetry, onStop}) {
        super();
        this._caster = caster;

        this._loader = this.add(new Loader());
        this._text = this.add(paragraph());
        this._bar = this.add(new BarLevel({
            style_class: 'slider screenlob-countdown',
            x_expand: true,
            accessible_name: _('Time left'),
        }));
        this._retry = button(_('Try Now'), onRetry, 'default');
        this.add(buttonRow(
            this._retry,
            // Translators: Button: stop trying to get the TV back
            button(_('Stop'), onStop)));

        this.update();
    }

    update() {
        const {deadline, mode, step} = this._caster.state;
        this._loader.text = stepText(step) ?? _('Connecting again…');
        const now = GLib.get_real_time() / GLib.USEC_PER_SEC;
        const left = Math.max(0, Math.ceil(deadline - now));

        const countdown = ngettext(
            '%d second left.', '%d seconds left.', left).format(left);
        this._text.text = mode === Mode.DESKTOP
            ? `${countdown} ${_('Your windows are safe.')}`
            : countdown;
        // The engine keeps trying anyway; by hand only a TV that is there.
        this._retry.reactive = this._caster.canTryNow;
        this._retry.can_focus = this._retry.reactive;
        this._bar.value = Math.min(1, left / RECONNECT_SECONDS);
    }
}

export class EngineProblemView extends View {
    constructor(caster, {onRetry}) {
        super();
        this._caster = caster;
        this._text = this.add(paragraph());
        this.add(button(_('Try Again'), onRetry, 'default'));
        this.update();
    }

    update() {
        this._text.text = healthText(this._caster.engine.health).body;
    }
}

/** A newer version is installed, and this one must not talk to its engine. */
export class UpdatedView extends View {
    constructor() {
        super();
        this.add(paragraph(_('Screenlob was updated. Log out and back in to finish.')));
    }
}
