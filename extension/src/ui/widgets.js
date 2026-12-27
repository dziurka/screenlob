// SPDX-License-Identifier: GPL-3.0-or-later
// The building blocks of the menu. They look like the rest of Quick Settings
// because they use the Shell's own style classes.

import Atk from 'gi://Atk';
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GObject from 'gi://GObject';
import Pango from 'gi://Pango';
import St from 'gi://St';

import {Spinner} from 'resource:///org/gnome/shell/ui/animation.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';

import {waitingIcon} from './icons.js';

const SPINNER_SIZE = 16;

/** One screen of the menu. Clicking inside keeps the menu open. */
export class View extends PopupMenu.PopupMenuSection {
    itemActivated() {
    }

    /** Shows the newest state; called often, so it must be cheap. */
    update() {
    }

    /** Shows new measurements, on the one screen that has them. */
    updateQuality() {
    }

    /** Adds something that is not a menu item, such as text or a button. */
    add(actor) {
        this.box.add_child(actor);
        return actor;
    }

    /** The place the keyboard should start from, or null for the top. */
    get initialFocus() {
        return null;
    }
}

/** A list that scrolls when it gets long. */
export class ScrollingList extends View {
    constructor() {
        super();
        this.actor = new St.ScrollView({
            style_class: 'screenlob-list',
            hscrollbar_policy: St.PolicyType.NEVER,
            overlay_scrollbars: true,
            child: this.box,
        });
        this.actor._delegate = this;
    }
}

/** A clickable row: icon, title and a quieter second line. */
export const Row = GObject.registerClass(
class ScreenlobRow extends PopupMenu.PopupBaseMenuItem {
    _init({icon = null, title = '', subtitle = '', wrap = false, onClick}) {
        super._init({style_class: 'screenlob-row'});

        this._icon = new St.Icon({style_class: 'popup-menu-icon', gicon: icon});
        this.add_child(this._icon);

        const lines = new St.BoxLayout({
            orientation: Clutter.Orientation.VERTICAL,
            x_expand: true,
            y_align: Clutter.ActorAlign.CENTER,
        });
        this.add_child(lines);

        // Titles from elsewhere can be endless, so only ours may wrap.
        this._title = wrap ? paragraph('', '') : new St.Label();
        lines.add_child(this._title);
        this._subtitle = paragraph('', 'screenlob-subtitle');
        lines.add_child(this._subtitle);

        this.label_actor = this._title;
        this.get_accessible().add_relationship(
            Atk.RelationType.DESCRIBED_BY, this._subtitle.get_accessible());

        this.setTexts(title, subtitle);
        this.connect('activate', () => onClick());
    }

    setTexts(title, subtitle = '') {
        this._title.text = title;
        this._subtitle.text = subtitle;
        this._subtitle.visible = subtitle !== '';
    }

    /** For one row out of several: its icon is a tick, kept in place by the others. */
    setChosen(chosen) {
        this._icon.opacity = chosen ? 255 : 0;
        if (chosen)
            this.add_accessible_state(Atk.StateType.CHECKED);
        else
            this.remove_accessible_state(Atk.StateType.CHECKED);
    }

    setIcon(icon) {
        this._icon.gicon = icon;
    }
});

/**
 * A spinner and one line about what is going on. It turns only while somebody
 * can see it, and not at all for those who asked GNOME for less motion.
 */
export const Loader = GObject.registerClass(
class ScreenlobLoader extends St.BoxLayout {
    _init(text = '') {
        super._init({style_class: 'screenlob-loader', x_expand: true});

        this._spinner = new Spinner(SPINNER_SIZE, {hideOnStop: true});
        this._spinner.y_align = Clutter.ActorAlign.CENTER;
        this.add_child(this._spinner);
        this._still = new St.Icon({
            style_class: 'popup-menu-icon',
            gicon: waitingIcon(),
            y_align: Clutter.ActorAlign.CENTER,
        });
        this.add_child(this._still);
        this._label = paragraph(text, '');
        this._label.y_align = Clutter.ActorAlign.CENTER;
        this.add_child(this._label);

        this._interface = new Gio.Settings({schema_id: 'org.gnome.desktop.a11y.interface'});
        this._interface.connectObject('changed', () => this._sync(), this);
        St.Settings.get().connectObject(
            'notify::enable-animations', () => this._sync(), this);
        this.connect('notify::mapped', () => this._sync());
        this._sync();
    }

    set text(text) {
        this._label.text = text;
    }

    get _wantsMotion() {
        // GNOME has two switches, and the second one is new.
        return St.Settings.get().enable_animations &&
            !(this._interface.settings_schema.has_key('reduced-motion') &&
              this._interface.get_string('reduced-motion') === 'reduce');
    }

    _sync() {
        const moving = this._wantsMotion;
        this._still.visible = !moving;
        if (moving && this.mapped)
            this._spinner.play();
        else
            this._spinner.stop();
    }
});

/** A paragraph that wraps. */
export function paragraph(text = '', styleClass = 'screenlob-text') {
    const label = new St.Label({text, style_class: styleClass, x_expand: true});
    label.clutter_text.set({
        line_wrap: true,
        line_wrap_mode: Pango.WrapMode.WORD_CHAR,
        ellipsize: Pango.EllipsizeMode.NONE,
    });
    return label;
}

/**
 * @param {string} label
 * @param {Function} onClick
 * @param {string} [styleClass] - "default" for the accent colour
 */
export function button(label, onClick, styleClass = '') {
    const actor = new St.Button({
        label,
        style_class: `button ${styleClass}`,
        can_focus: true,
        x_expand: true,
    });
    actor.connect('clicked', () => onClick());
    return actor;
}

/** Buttons next to each other, all equally wide. */
export function buttonRow(...buttons) {
    const row = new St.BoxLayout({
        style_class: 'screenlob-buttons',
        x_expand: true,
    });
    row.layout_manager.homogeneous = true;
    buttons.forEach(child => row.add_child(child));
    return row;
}
