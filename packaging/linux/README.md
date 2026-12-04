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
