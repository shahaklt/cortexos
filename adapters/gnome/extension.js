import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import { Extension } from 'resource:///org/gnome/shell/extensions/extension.js';

function sendFocus(window) {
    const app = window?.get_gtk_application_id() || window?.get_wm_class() || '';
    const title = window?.get_title() || '';
    Gio.DBus.session.call('org.corpusbrain.Focus', '/org/corpusbrain/Focus',
        'org.corpusbrain.Focus', 'Update', new GLib.Variant('(ss)', [app, title]),
        null, Gio.DBusCallFlags.NO_AUTO_START, 1000, null, (connection, result) => {
            try {
                connection.call_finish(result);
            } catch {
                // The local recorder is stopped or paused.
            }
        });
}

export default class CorpusbrainFocus extends Extension {
    enable() {
        this.focusSignal = global.display.connect('notify::focus-window', () => this.subscribe());
        this.subscribe();
    }

    subscribe() {
        this.disconnectTitle();
        this.window = global.display.focus_window;
        if (this.window)
            this.titleSignal = this.window.connect('notify::title', () => sendFocus(this.window));
        sendFocus(this.window);
    }

    disconnectTitle() {
        if (this.titleSignal)
            this.window.disconnect(this.titleSignal);
        this.titleSignal = 0;
    }

    disable() {
        global.display.disconnect(this.focusSignal);
        this.disconnectTitle();
        this.window = null;
        sendFocus(null);
    }
}
