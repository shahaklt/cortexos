# Desktop focus adapters

Start the recorder explicitly with `cortexos /absolute/path/to/record.db --watch-compositor-focus`. Then enable the adapter for your desktop. The recorder listens on the user session bus. It drops the bus name when paused or stopped.

- Plasma 6: package the contents of `kwin/` as a KWin Script and enable **cortexOS Focus** in System Settings. The script uses KWin's window activation and caption signals.
- GNOME Shell: package the contents of `gnome/` as a Shell extension with UUID `focus@cortexos.local` and enable it from Extensions. The extension uses focused-window and title notifications. Live version compatibility still needs verification.

The adapters send app IDs and titles over the local session bus when focus or title changes. There is no network transport. After restarting the recorder, switch windows to send a fresh sample.
