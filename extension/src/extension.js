// SPDX-License-Identifier: GPL-3.0-only
// Puts the parts together when the extension is switched on, and takes every
// one of them away again when it is switched off.

import St from 'gi://St';

import {PACKAGE_VERSION} from 'resource:///org/gnome/shell/misc/config.js';
import {Extension, gettext as _} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {Caster} from './lib/caster.js';
import {tvDetails} from './lib/details.js';
import {Health} from './lib/engine.js';
import {Muter} from './lib/muter.js';
import {Notifier} from './lib/notifier.js';
import {Updater} from './lib/updater.js';
import {appIcon} from './ui/icons.js';
import {endingText} from './ui/texts.js';
import {CastIndicator, CastTile} from './ui/tile.js';

export default class ScreenlobExtension extends Extension {
    enable() {
        this._settings = this.getSettings();
        this._caster = new Caster(this._settings, this.getLogger(), {
            version: this.metadata['version-name'],
            metadataPath: this.dir.get_child('metadata.json').get_path(),
        });
        this._muter = new Muter(this._settings, this._caster);
        this._notifier = new Notifier(this.metadata.name, appIcon());
        this._updater = new Updater(this._settings, this._caster,
            new Notifier(this.metadata.name, appIcon()), this.metadata['version-name']);

        this._tile = new CastTile(this._caster, this._muter, {
            openSettings: () => this.openPreferences(),
            copyDetails: () => this._copyDetails(),
        });
        this._indicator = new CastIndicator(this._caster);
        this._indicator.quickSettingsItems.push(this._tile);
        const {quickSettings} = Main.panel.statusArea;
        quickSettings.addExternalIndicator(this._indicator);
        // The tile names a TV only if it is there, so look as soon as it is seen.
        quickSettings.menu.connectObject('open-state-changed',
            (_menu, open) => this._lookForTvs(open), this);
        if (quickSettings.menu.isOpen)
            this._lookForTvs(true);

        // Only now ask what is going on: a cast may have been running all along,
        // and until we know, hidden notifications have to stay hidden.
        const caster = this._caster;
        this._caster.open().then(() => {
            if (this._caster !== caster)
                return;
            caster.connectObject(
                'changed', () => this._sync(),
                'quality', () => this._tile.castMenu.syncQuality(),
                'ended', (_caster, state, previous) => this._onEnded(state, previous),
                this);
            this._sync();
        });
    }

    disable() {
        Main.panel.statusArea.quickSettings.menu.disconnectObject(this);
        this._caster.disconnectObject(this);
        this._updater.destroy();
        this._muter.destroy();
        this._tile.destroyWithMenu();
        this._indicator.destroy();
        this._notifier.clear();
        // The cast goes on without us; only the search for TVs stops.
        this._caster.close();

        this._caster = null;
        this._updater = null;
        this._muter = null;
        this._tile = null;
        this._indicator = null;
        this._notifier = null;
        this._settings = null;
    }

    _sync() {
        this._muter.sync();
        this._tile.sync();
        this._indicator.sync();
    }

    _lookForTvs(looking) {
        if (looking) {
            this._caster.lookForUpdate();
            this._caster.engine.startDiscovery();
        } else {
            this._caster.engine.stopDiscovery();
        }
    }

    _onEnded(state, previous) {
        const crashed = this._caster.engine.health === Health.CRASHED;
        // Without a reason, or with "user", nobody needs to be told.
        if (!crashed && (!state.reason || state.reason === 'user'))
            return;

        const tvName = this._caster.currentTv?.name ?? previous.device;
        const text = crashed
            ? _('The casting engine has stopped working.')
            : endingText(state.reason, {
                tvName, mode: previous.mode, receiver: this._caster.receiver,
            });

        this._tile.castMenu.showProblem(text);
        this._notifier.show({
            title: _('Casting has ended'),
            body: text,
            buttons: this._caster.canStartAgain
                ? [[_('Connect Again'), () => this._startAgain()]] : [],
        });
    }

    async _copyDetails() {
        const text = await tvDetails(
            this._settings, this.metadata['version-name'], PACKAGE_VERSION);
        St.Clipboard.get_default().set_text(St.ClipboardType.CLIPBOARD, text);
    }

    _startAgain() {
        // A TV that is not there yet is for the user to start, once it shows up.
        if (!this._caster.startAgain())
            Main.panel.statusArea.quickSettings.menu.open();
    }
}
