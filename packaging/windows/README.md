# Windows packaging and port (Windows 11 and Windows 10 2004+)

## Build requirements

Build natively on Windows 10 2004+ (build 19041+) or Windows 11 x64 with:

- Visual Studio 2022 Build Tools (C++17)
- Rust 1.88+ (`x86_64-pc-windows-msvc`)
- Qt 6 (Qt Quick, Qt Quick Controls, Qt SQLite, Qt WebChannel, Qt WebEngine) with `qmake6` and `windeployqt6`
- Optional: Inno Setup 6 (`ISCC.exe`) for the per-user installer `.exe`

```powershell
cargo build --locked --release
New-Item -ItemType Directory -Force desktop\build | Out-Null
Push-Location desktop\build
qmake6 ..\cortexos-desktop.pro
nmake release
Pop-Location

.\packaging\windows\build.ps1 `
    -OutDir dist\windows `
    -BackendBinary target\release\cortexos.exe `
    -DesktopBinary desktop\build\release\cortexos-desktop.exe
```

## No elevation for the base app

- Installs per-user under `%LOCALAPPDATA%\Programs\cortexos` (`PrivilegesRequired=lowest`).
- Managed record path: `%LOCALAPPDATA%\cortexos\record.db`.
- Cloud-sync guard rejects OneDrive, Dropbox, Google Drive, iCloud Drive, and Nextcloud paths unless `CORTEXOS_ALLOW_SYNCED_RECORD=1`.
- Windows Search exclusion sets `FILE_ATTRIBUTE_NOT_CONTENT_INDEXED` via `attrib +I` without requiring admin rights.
- BitLocker inspection tries `manage-bde -status` and falls back to the non-elevated `Shell.Application` `System.Volume.BitLockerProtection` extended property.

## Capture sources on Windows

- **Files and Markdown vault**: native `ReadDirectoryChangesW` via `notify`.
- **PowerShell PSReadLine backfill**:
  ```powershell
  cortexos.exe --default-record --import-shell-history powershell `
      "$env:APPDATA\Microsoft\Windows\PowerShell\PSReadLine\ConsoleHost_history.txt"
  ```
- **Live PowerShell hook**: dot-source `hooks\powershell.ps1` from your `$PROFILE`.
- **Browsers**: Chromium/Edge/Brave/Chrome/Firefox SQLite read-only snapshot backfill and optional browser extension.
- **Platform diagnostics**: run `cortexos.exe --default-record --platform-status` to check PSReadLine, Windows Search exclusion, and BitLocker status.
- **Ambient capture (opt-in)**: foreground window and title through a WinEvent hook, idle time,
  clipboard (plain text under 4 KB, secret-screened, skipped when a password manager marks it
  `ExcludeClipboardContentFromMonitorProcessing`) and, with `--screenshots`, a PrintWindow capture
  every 60 s or on window change that is stored only after OCR secret screening:
  ```powershell
  cortexos.exe --default-record --watch-windows-focus --clipboard [--screenshots]
  ```
  To record from every sign-in, run `cortexos.exe background install` (the installer offers it).
  It registers the per-user task `\cortexos\Background`, falling back to the per-user Run key,
  without elevation. The task runs `--watch-all`: focus, idle and clipboard capture, plus Google
  documents and linked devices when those are set up, all at idle priority. Use
  `background uninstall` to remove it and `background status` to check it. It replaces the older
  `\cortexos\AmbientCapture` task.
  Pause, resume and status use the same switches as Linux (`--capture-pause ambient`, Capture panel).
- **Global daily-note shortcut**: `Ctrl+Alt+D` registers via Win32 `RegisterHotKey` while a vault is connected.

## Nightly maintenance Task Scheduler

Register the per-user task (`LeastPrivilege`, 04:00 local) without elevation:

```powershell
schtasks /Create /TN "\cortexos\NightlyMaintenance" `
    /XML "$env:LOCALAPPDATA\Programs\cortexos\cortexos-maintenance-task.xml" /F
```
