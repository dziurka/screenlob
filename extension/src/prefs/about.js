// SPDX-License-Identifier: GPL-3.0-only
// Who made this, from what, and how to get rid of it.

import Adw from 'gi://Adw';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Gtk from 'gi://Gtk';

import {gettext as _} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

import {installedScript, runScript} from '../lib/scripts.js';
import {installedText} from './installation.js';

const AUTHOR = 'dziurka';

// Work of others with a text of its own in the installed folder.
const OTHERS = [
    ['Moonshine', 'https://github.com/hgaiser/moonshine', 'LICENSE-moonshine'],
    ['omarchy-airplay', 'https://github.com/jonspinks/omarchy-airplay', 'LICENSE-omarchy-airplay'],
    ['DashCast', 'https://github.com/madmod/dashcast', 'LICENSE-dashcast'],
    ['Open Screen', 'https://chromium.googlesource.com/openscreen/', 'LICENSE-openscreen'],
];

/** The list of every library, with the licences in full; made for the engine. */
const CREDITS = 'credits.txt';

export function aboutGroup(settings, metadata, window, detailsRow) {
    const group = new Adw.PreferencesGroup();
    const updates = new Adw.SwitchRow({
        title: _('Check for updates once a day'),
        subtitle: _('Asks GitHub which version is the newest'),
    });
    settings.bind('check-for-updates', updates, 'active', Gio.SettingsBindFlags.DEFAULT);
    group.add(updates);
    group.add(detailsRow);
    group.add(linkRow({
        title: _('About Screenlob'),
        subtitle: _('Version %s').format(metadata['version-name']),
        onClick: () => aboutDialog(metadata).present(window),
    }));

    const credits = installedText(CREDITS);
    if (credits) {
        group.add(linkRow({
            title: _('Open-Source Licences'),
            subtitle: _('Everything Screenlob is built from'),
            onClick: () => textDialog(_('Open-Source Licences'), credits).present(window),
        }));
    }

    const script = installedScript('uninstall.sh');
    if (script)
        group.add(removalRow(script, window));
    return group;
}

function linkRow({title, subtitle, onClick}) {
    const row = new Adw.ActionRow({title, subtitle, use_markup: false, activatable: true});
    row.add_suffix(new Gtk.Image({icon_name: 'go-next-symbolic'}));
    row.connect('activated', onClick);
    return row;
}

function aboutDialog(metadata) {
    const engine = installedText('ENGINE-VERSION');
    const description = _('Shows your screen, an extra desktop or a single window on a TV, straight from Quick Settings.');
    const dialog = new Adw.AboutDialog({
        application_name: metadata.name,
        application_icon: 'screenlob-off-symbolic',
        version: metadata['version-name'],
        developer_name: AUTHOR,
        developers: [AUTHOR],
        copyright: `© 2026 ${AUTHOR}`,
        license_type: Gtk.License.GPL_3_0_ONLY,
        website: metadata.url,
        comments: engine
            ? `${description}\n\n${_('Casting engine: %s').format(engine)}` : description,
    });
    dialog.add_legal_section(_('Trademarks'), null, Gtk.License.CUSTOM,
        _('Screenlob is an independent project, not affiliated with or endorsed by Google, Apple or Samsung. Google Cast and Chromecast are trademarks of Google LLC. AirPlay is a trademark of Apple Inc. Samsung is a trademark of Samsung Electronics Co., Ltd.'));
    for (const [name, url, file] of OTHERS) {
        const text = installedText(file);
        if (text) {
            dialog.add_legal_section(name, null, Gtk.License.CUSTOM,
                `${url}\n\n${GLib.markup_escape_text(text, -1)}`);
        }
    }
    return dialog;
}

/** A long text. The list of libraries has thousands of lines. */
function textDialog(title, text) {
    const view = new Gtk.TextView({
        editable: false,
        cursor_visible: false,
        wrap_mode: Gtk.WrapMode.WORD_CHAR,
        left_margin: 18,
        right_margin: 18,
        top_margin: 12,
        bottom_margin: 18,
    });
    // The rules between the chapters are longer than a line here.
    view.buffer.text = text.replace(/^={20,}$/gm, '─'.repeat(24));

    const content = new Adw.ToolbarView({
        content: new Gtk.ScrolledWindow({child: view, vexpand: true}),
    });
    content.add_top_bar(new Adw.HeaderBar());
    return new Adw.Dialog({title, child: content, content_width: 640, content_height: 700});
}

function removalRow(script, window) {
    const command = script.replace(GLib.get_home_dir(), '~');
    const row = new Adw.ActionRow({
        title: _('Remove Screenlob'),
        subtitle: _('Also from a terminal: %s').format(command),
        use_markup: false,
    });
    const button = new Gtk.Button({
        label: _('Remove…'),
        valign: Gtk.Align.CENTER,
        css_classes: ['destructive-action'],
    });
    row.add_suffix(button);
    row.activatable_widget = button;

    button.connect('clicked', () => confirmRemoval(window, async () => {
        button.sensitive = false;
        const {ok: removed} = await runScript(script);
        button.sensitive = !removed;
        reportRemoval(window, removed);
    }));
    return row;
}

function confirmRemoval(window, onConfirmed) {
    const dialog = new Adw.AlertDialog({
        heading: _('Remove Screenlob?'),
        body: _('This removes the extension, the casting engine, all settings, and the remembered TVs with their pairing. If you are casting now, casting will end.'),
        default_response: 'cancel',
        close_response: 'cancel',
    });
    dialog.add_response('cancel', _('Cancel'));
    dialog.add_response('remove', _('Remove'));
    dialog.set_response_appearance('remove', Adw.ResponseAppearance.DESTRUCTIVE);
    dialog.connect('response::remove', () => onConfirmed());
    dialog.present(window);
}

function reportRemoval(window, removed) {
    const dialog = removed
        ? new Adw.AlertDialog({
            heading: _('Screenlob Is Removed'),
            body: _('Nothing of it is left. You do not have to log out.'),
        })
        : new Adw.AlertDialog({
            heading: _('Could Not Remove Everything'),
            body: _('Try the command in a terminal. It will say what is wrong.'),
        });
    dialog.add_response('close', _('Close'));
    if (removed)
        dialog.connect('response', () => window.close());
    dialog.present(window);
}
