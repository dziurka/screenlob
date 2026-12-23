// SPDX-License-Identifier: GPL-3.0-or-later
// The building blocks of the menu. They look like the rest of Quick Settings
// because they use the Shell's own style classes.

import Atk from 'gi://Atk';
import Clutter from 'gi://Clutter';
import GObject from 'gi://GObject';
import Pango from 'gi://Pango';
import St from 'gi://St';

import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';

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
    _init({icon = null, title = '', subtitle = '', onClick}) {
        super._init({style_class: 'screenlob-row'});

        this._icon = new St.Icon({style_class: 'popup-menu-icon', gicon: icon});
        this.add_child(this._icon);

        const lines = new St.BoxLayout({
            orientation: Clutter.Orientation.VERTICAL,
            x_expand: true,
            y_align: Clutter.ActorAlign.CENTER,
        });
        this.add_child(lines);

        this._title = new St.Label();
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

    setIcon(icon) {
        this._icon.gicon = icon;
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
