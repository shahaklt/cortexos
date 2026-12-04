# corpusbrain browser capture

Load this folder as an unpacked extension in Chromium-family browsers. For Firefox, stage a copy with `manifest.firefox.json` renamed to `manifest.json`, then load it through `about:debugging`. The extension starts paused each browser session. Click its toolbar icon to start or stop capture. The badge shows ON while capture is enabled and ! when the native host reports an error.

Register a native messaging host named `org.corpusbrain.capture` with your browser. Its executable can be a local script along these lines:

```sh
#!/bin/sh
exec /absolute/path/to/corpusbrain /absolute/path/to/record.db --browser-native-host
```

The host manifest requires the name above, a description, the absolute path to the executable script, and `"type": "stdio"`. In Chromium, set `allowed_origins` to an array containing `chrome-extension://YOUR_EXTENSION_ID/`. In Firefox, set `allowed_extensions` to `["capture@corpusbrain.local"]`. Place the manifest in the browser's native messaging host directory as `org.corpusbrain.capture.json`.

Dwell ends when you switch tabs, navigate, lose browser focus, or turn capture off. Closing the whole browser abruptly can leave the final visit unsent. The extension communicates with the local host via stdio.

For Chromium, the host belongs in `NativeMessagingHosts` directly under the user data directory, including when the browser is launched with a custom `--user-data-dir`. Firefox's Linux per-user directory is `~/.mozilla/native-messaging-hosts`.
