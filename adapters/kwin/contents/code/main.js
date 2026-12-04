let current = null;

function sendFocus() {
    const window = current;
    const app = window ? window.desktopFileName || String(window.resourceClass) : '';
    const title = window ? window.caption : '';
    callDBus('org.corpusbrain.Focus', '/org/corpusbrain/Focus', 'org.corpusbrain.Focus',
        'Update', app, title);
}

function subscribe(window) {
    if (current) {
        current.captionChanged.disconnect(sendFocus);
        current.closed.disconnect(clearFocus);
    }
    current = window;
    if (current) {
        current.captionChanged.connect(sendFocus);
        current.closed.connect(clearFocus);
    }
    sendFocus();
}

function clearFocus() {
    subscribe(null);
}

workspace.windowActivated.connect(subscribe);
subscribe(workspace.activeWindow);
