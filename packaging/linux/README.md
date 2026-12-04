# Linux packaging

## Debian package

Build on the target Debian release and architecture with Rust 1.88 or newer,
Qt 6 development packages, qmake, a C++17 compiler, libxcb headers and the Debian
packaging tools. The desktop also needs Qt Quick and WebEngine. The package
builder uses Debian shared-library metadata from the build host to resolve
binary dependencies.

```sh
cargo build --locked --release
mkdir -p desktop/build
(cd desktop/build && qmake6 ../corpusbrain-desktop.pro && make -j2)
packaging/linux/debian/build.sh /tmp/corpusbrain.deb \
    target/release/corpusbrain desktop/build/corpusbrain-desktop
```

Install the resulting package on the matching release. Launch **corpusbrain**
from the desktop menu or run `corpusbrain-desktop`. The launcher uses the
managed record unless an explicit database path is supplied.

The package includes the systemd user timer. Enable it for the managed record
with `systemctl --user enable --now corpusbrain-maintenance.timer`. It runs
at 04:00 local time. The last report is visible in Capture → Retention and
in the journal for `corpusbrain-maintenance.service`.

The optional browser extension is staged at
`/usr/share/corpusbrain/browser-extension`. Follow its registration instructions
and point the native messaging manifest at
`/usr/lib/corpusbrain/corpusbrain-browser-host` for the managed record. Browser
registration is per profile. The package also includes the optional shell
hooks, compositor adapters and asset attribution under `/usr/share`.

## Fedora RPM

Build the release binaries on the target Fedora release and architecture with
the equivalent Qt and Rust toolchain and `rpm-build`. Use the same Rust and
qmake commands above, then build the binary RPM.

```sh
packaging/linux/rpm/build.sh /tmp/corpusbrain.rpm \
    target/release/corpusbrain desktop/build/corpusbrain-desktop
```

RPM generates the ELF dependency requirements and the spec lists packages for
the dynamically loaded Qt modules. Launch, browser registration and the optional
user timer work through the same paths described above.

## AppImage

Stage and bundle a portable AppImage using the shared staging layout plus
`packaging/linux/appimage/AppRun`:

```sh
BUNDLE_QT_WEBENGINE=1 RUN_LINUXDEPLOY=1 \
    packaging/linux/appimage/build.sh /tmp/corpusbrain.AppImage \
    target/release/corpusbrain desktop/build/corpusbrain-desktop
```

Pass `--stage-only /tmp/corpusbrain.AppDir` to verify the relocatable AppDir
without `appimagetool`. `AppRun` supports launching the desktop directly as well
as `--backend`, `--maintenance`, and `--browser-host` subcommands so the
AppImage can also back shell hooks, cron/systemd maintenance, and native
browser messaging.

## Flatpak

Build a single-file bundle with `flatpak-builder` using the KDE 6.8 runtime,
Qt WebEngine BaseApp, and the Rust SDK extension:

```sh
packaging/linux/flatpak/build.sh /tmp/corpusbrain.flatpak
```

Run `packaging/linux/flatpak/build.sh --validate` to check the manifest and
AppStream metainfo locally.

### Flatpak permissions and portal limits

The Flatpak manifest (`org.corpusbrain.Desktop.yml`) intentionally avoids
blanket `--filesystem=host` and disables `--share=network` by default:

- **Managed record**: stored under `xdg-data/corpusbrain` with mode `0700`.
- **Markdown vaults**: opened through the XDG FileChooser/Document portal.
- **Screenshots and global daily-note shortcut**: routed through
  `org.freedesktop.portal.Screenshot` and
  `org.freedesktop.portal.GlobalShortcuts`. Compositors without those portals
  keep the in-window shortcut (`Ctrl+Alt+D`).
- **Host capture limits**: inside the sandbox, shell history files, host Git
  repositories, browser SQLite profiles, native browser messaging hosts,
  `findmnt`/`lsblk` encryption probes, and host systemd user timers are not
  visible unless the user explicitly grants read-only overrides (or installs
  the native deb/rpm/AppImage build for full host activity capture).
- **Optional outbound routes**: local Ollama loopback and hosted evidence
  lookup require `--share=network` via `flatpak override --user`.
