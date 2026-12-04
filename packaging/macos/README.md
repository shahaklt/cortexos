# macOS packaging and port (macOS 14+ Apple Silicon)

## Build requirements

Build natively on Apple Silicon (`aarch64-apple-darwin`, macOS 14 Sonoma or newer) with:

- Xcode Command Line Tools
- Rust 1.88+ (`aarch64-apple-darwin`)
- Qt 6 (Qt Quick, Qt Quick Controls, Qt SQLite, Qt WebChannel, Qt WebEngine) with `qmake6` and `macdeployqt`

```sh
cargo build --locked --release --target aarch64-apple-darwin
mkdir -p desktop/build
(cd desktop/build && qmake6 ../corpusbrain-desktop.pro && make -j$(sysctl -n hw.ncpu))
packaging/macos/build-dmg.sh /tmp/corpusbrain-arm64.dmg \
    target/aarch64-apple-darwin/release/corpusbrain \
    desktop/build/corpusbrain-desktop.app/Contents/MacOS/corpusbrain-desktop
```

Pass `--stage-only /tmp/corpusbrain.app` to assemble and inspect the `.app` bundle layout without `macdeployqt` or `hdiutil`.

## Managed record, encryption, and Spotlight

- Managed record path: `~/Library/Application Support/corpusbrain/record.db` (override base via `CORPUSBRAIN_DATA_HOME`).
- Directory permissions: `0700`.
- Cloud-sync guard: refuses paths under `iCloud Drive`, `Mobile Documents`, `CloudStorage`, `Dropbox`, `OneDrive`, `Google Drive`, and `Nextcloud` unless `CORPUSBRAIN_ALLOW_SYNCED_RECORD=1`.
- Spotlight exclusion: creates `.metadata_never_index` inside the managed record directory.
- FileVault inspection: `corpusbrain <db> --record-encryption` probes the backing volume via `diskutil info` and `fdesetup status`.

## Permissions and platform checks

Run `corpusbrain --default-record --platform-status` to inspect live permissions and System Settings deep links:

- **Full Disk Access** (`x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles`): optional; needed only for Safari `History.db` backfill (`--import-browser safari ~/Library/Safari/History.db`).
- **Accessibility** (`x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility`): optional; needed for active window title observation.
- **Screen Recording** (`x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture`): optional; needed only if ambient screenshots are enabled.
- **FSEvents**: handled natively by `notify` for Markdown vault watching and opted-in file watching without elevation.

## Nightly maintenance LaunchAgent

Copy `Contents/Resources/launchagents/org.corpusbrain.maintenance.plist` to `~/Library/LaunchAgents/` and load it:

```sh
cp /Applications/corpusbrain.app/Contents/Resources/launchagents/org.corpusbrain.maintenance.plist \
   ~/Library/LaunchAgents/
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/org.corpusbrain.maintenance.plist
```

## Signing and notarization

Provide a Developer ID Application identity and an `xcrun notarytool` keychain profile:

```sh
SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" \
NOTARY_PROFILE="corpusbrain-notary" \
packaging/macos/build-dmg.sh /tmp/corpusbrain-arm64.dmg \
    target/aarch64-apple-darwin/release/corpusbrain \
    desktop/build/corpusbrain-desktop.app/Contents/MacOS/corpusbrain-desktop
```

`entitlements.plist` enables the Hardened Runtime exceptions required by Qt WebEngine (`allow-jit`, `allow-unsigned-executable-memory`, `disable-library-validation`).
