// SPDX-License-Identifier: GPL-3.0-only
// Decides which screen the menu shows. The engine's state always comes first;
// only when nothing is being cast does it matter where the user has clicked.

import GLib from 'gi://GLib';

import {gettext as _} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {Mode} from '../lib/constants.js';
import {Health} from '../lib/engine.js';
import {stateIcon} from './icons.js';
import {healthText, modeName, protocolName} from './texts.js';
import {CastingView} from './views/casting.js';
import {ConnectionView, ModeView, PurposeView, WindowView} from './views/choose.js';
import {
    ConnectingView, EngineProblemView, PinView, ReconnectingView, UpdatedView,
} from './views/connect.js';
import {ListView} from './views/list.js';

export class CastMenu {
    /**
     * @param {QuickToggleMenu} menu - the empty menu of the tile
     * @param {Caster} caster
     * @param {Muter} muter
     * @param {object} actions
     * @param {Function} actions.openSettings
     * @param {Function} actions.copyDetails - of the last cast, resolves when done
     */
    constructor(menu, caster, muter, {openSettings, copyDetails}) {
        this._menu = menu;
        this._caster = caster;
        this._muter = muter;
        this._openSettings = openSettings;
        this._copyDetails = copyDetails;

        // Where the user is: null, or {name: 'mode' | 'window', tv, remember},
        // or while casting {name: 'purpose' | 'connection'}.
        this._page = null;
        this._problem = '';
        this._castFailed = false;
        this._view = null;
        this._viewName = '';
        this._tickId = 0;
        // Replaced screens that still have to be destroyed.
        this._oldViews = [];
        this._cleanUpId = 0;
        this._focusId = 0;

        menu.connectObject('open-state-changed',
            (_menu, open) => this._onOpenChanged(open), this);
        this.sync();
    }

    destroy() {
        this._stopTicking();
        if (this._focusId)
            GLib.source_remove(this._focusId);
        this._focusId = 0;
        this._menu.disconnectObject(this);
        this._view?.destroy();
        this._view = null;
        this._destroyOldViews();
    }

    /** Why a cast has ended, shown above the list until the menu is closed. */
    showProblem(text) {
        this._problem = text;
        this._castFailed = true;
        this._page = null;
        this.sync();
    }

    /** Casts what is remembered for this TV, or asks. */
    pick(tv) {
        this._forgetProblem();
        const mode = this._caster.modeFor(tv.id);
        if (mode && mode !== Mode.WINDOW)
            this._start(tv, mode);
        else
            this._go({name: mode ? 'window' : 'mode', tv, remember: false});
    }

    sync() {
        // It is about a running cast, so it ends together with it.
        if (['purpose', 'connection'].includes(this._page?.name) &&
            this._caster.state.state !== 'casting')
            this._page = null;
        const name = this._wantedView();
        if (name !== this._viewName)
            this._replaceView(name);
        else
            this._view.update(this._listProblem());
        this._updateHeader(name);

        if (this._menu.isOpen && name === 'reconnecting')
            this._startTicking();
        else
            this._stopTicking();
    }

    /** Once a second while casting, so only for a menu that somebody can see. */
    syncQuality() {
        if (this._menu.isOpen)
            this._view.updateQuality();
    }

    _wantedView() {
        const {state} = this._caster;
        switch (state.state) {
        case 'connecting':
        case 'needs_pin':
        case 'reconnecting':
            return state.state;
        case 'casting':
            return ['window', 'purpose', 'connection'].includes(this._page?.name)
                ? this._page.name : 'casting';
        }
        if (this._caster.outdated)
            return 'updated';
        if (this._caster.engine.health !== Health.OK)
            return 'problem';
        return this._page?.name ?? 'list';
    }

    _createView(name) {
        const {_caster: caster, _page: page} = this;
        const onStop = () => caster.stop();
        const onRetry = () => caster.startAgain();

        switch (name) {
        case 'connecting':
            return new ConnectingView(caster, {onStop});
        case 'needs_pin':
            return new PinView(caster, {onCancel: () => caster.cancelPin()});
        case 'reconnecting':
            return new ReconnectingView(caster, {onRetry, onStop});
        case 'casting':
            return new CastingView(caster, this._muter, {
                onStop,
                onMode: mode => this._switchMode(mode),
                onConnection: () => this._go({name: 'purpose'}),
            });
        case 'purpose':
            return new PurposeView(caster, {
                onPick: purpose => this._choose(purpose),
                onManual: () => this._go({name: 'connection'}),
                onBack: () => this._go(null),
            });
        case 'connection':
            return new ConnectionView(caster, {
                onPick: way => this._choose(way),
                onBack: () => this._go({name: 'purpose'}),
            });
        case 'problem':
            return new EngineProblemView(caster, {
                onRetry: () => caster.engine.startDiscovery(),
            });
        case 'updated':
            return new UpdatedView();
        case 'mode':
            return new ModeView(caster.wantsToRemember(page.tv.id), {
                onPick: (mode, remember) => this._onModePicked(mode, remember),
                onBack: () => this._go(null),
            });
        case 'window':
            return new WindowView({
                onPick: id => this._onWindowPicked(id),
                onBack: () => this._go(page.previous ?? null),
            });
        default:
            return new ListView(caster, {
                onPick: id => this.pick(caster.engine.devices.find(tv => tv.id === id)),
                onSettings: () => {
                    Main.panel.closeQuickSettings();
                    this._openSettings();
                },
            });
        }
    }

    _replaceView(name) {
        const focus = global.stage.get_key_focus();
        const hadFocus = !!focus && !!this._view?.actor.contains(focus);

        const old = this._view;
        this._viewName = name;
        this._view = this._createView(name);
        this._menu.addMenuItem(this._view);
        this._view.update(this._listProblem());

        // Move the focus before its old place is gone, or the keyboard is lost.
        const target = this._view.initialFocus;
        if (this._menu.isOpen && target)
            target.grab_key_focus();
        else if (hadFocus)
            this._menu.actor.grab_key_focus();
        if (old)
            this._destroyLater(old);
    }

    /** The row that was just clicked is still busy, so it cannot go at once. */
    _destroyLater(view) {
        view.actor.hide();
        this._oldViews.push(view);
        this._cleanUpId ||= GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
            this._cleanUpId = 0;
            this._destroyOldViews();
            return GLib.SOURCE_REMOVE;
        });
    }

    _destroyOldViews() {
        if (this._cleanUpId)
            GLib.source_remove(this._cleanUpId);
        this._cleanUpId = 0;
        this._oldViews.splice(0).forEach(view => view.destroy());
    }

    _updateHeader(name) {
        const {state, currentTv, engine} = this._caster;
        const tvName = currentTv?.name ?? '';
        const headers = {
            connecting: [tvName, protocolName(state.protocol) || modeName(state.mode)],
            needs_pin: [_('Enter the PIN'), tvName],
            reconnecting: [_('Connection lost'), tvName],
            casting: [tvName, modeName(state.mode)],
            purpose: [_('What are you casting?'), tvName],
            // Translators: Title of a list of ways to send the picture; the name of the TV is below
            connection: [_('Connection'), tvName],
            updated: ['Screenlob', ''],
            problem: [healthText(engine.health).title, ''],
            mode: [_('What to show?'), this._page?.tv?.name],
            window: [_('Which window?'), this._page?.tv?.name],
            list: [_('Choose a TV'), ''],
        };
        this._menu.setHeader(stateIcon(state), ...headers[name]);
        // A sentence, which GNOME would cut off in some languages.
        const title = this._menu._headerTitle;
        if (name === 'problem')
            title?.add_style_class_name('screenlob-long-title');
        else
            title?.remove_style_class_name('screenlob-long-title');
    }

    _listProblem() {
        const {refused} = this._caster;
        return {
            problem: this._problem ||
                (refused ? _('Casting could not start. Try again.') : ''),
            // Those are about the last cast, and not about every problem.
            onCopyDetails: this._castFailed || refused && !this._problem
                ? () => this._copyDetails() : null,
        };
    }

    _forgetProblem() {
        this._problem = '';
        this._castFailed = false;
    }

    _go(page) {
        this._page = page;
        // The same kind of page may now be about another TV.
        this._viewName = '';
        this.sync();
    }

    /** The screen says where the keyboard belongs, each time it is opened. */
    _focusLater() {
        this._focusId ||= GLib.idle_add(GLib.PRIORITY_DEFAULT, () => {
            this._focusId = 0;
            if (this._menu.isOpen)
                this._view.initialFocus?.grab_key_focus();
            return GLib.SOURCE_REMOVE;
        });
    }

    _start(tv, mode, windowId) {
        this._page = null;
        // It was there when the user began to choose.
        if (!this._caster.start(tv, mode, windowId))
            this._problem = _('%s cannot be found. Check that it is on.').format(tv.name);
        this.sync();
    }

    _onModePicked(mode, remember) {
        const {tv} = this._page;
        if (mode === Mode.WINDOW) {
            this._go({name: 'window', tv, remember, previous: this._page});
            return;
        }
        if (remember)
            this._caster.remember(tv, mode);
        this._start(tv, mode);
    }

    _onWindowPicked(id) {
        const {tv, remember} = this._page;
        if (remember)
            this._caster.remember(tv, Mode.WINDOW);
        if (this._caster.state.state === 'casting') {
            this._page = null;
            this._caster.setMode(Mode.WINDOW, id);
            this.sync();
        } else {
            this._start(tv, Mode.WINDOW, id);
        }
    }

    _switchMode(mode) {
        // One window can be swapped for another one, so ask every time.
        if (mode === Mode.WINDOW)
            this._go({name: 'window', tv: this._caster.currentTv, remember: false});
        else if (mode !== this._caster.state.mode)
            this._caster.setMode(mode);
    }

    _choose(choice) {
        this._page = null;
        if (choice !== this._caster.choice)
            this._caster.choose(choice);
        this.sync();
    }

    _onOpenChanged(open) {
        if (!open) {
            this._caster.clearRefusal();
            this._forgetProblem();
            this._page = null;
        }
        this.sync();
        if (open) {
            this._view.onOpened();
            // GNOME moves the focus to the menu itself right after this.
            this._focusLater();
        }
    }

    _startTicking() {
        if (this._tickId)
            return;
        this._tickId = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 1, () => {
            this._view.update();
            return GLib.SOURCE_CONTINUE;
        });
    }

    _stopTicking() {
        if (this._tickId)
            GLib.source_remove(this._tickId);
        this._tickId = 0;
    }
}
