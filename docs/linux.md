# Building and installing on Linux

Until CI can build packages again, build cortexOS on the Linux machine itself. One script does what
the CI's Linux job does: install build tools, run the tests, build the recorder and the desktop
app, and package a `.deb`.

## Quick start (Ubuntu 26.04, Debian 13 or newer)

```sh
git clone https://github.com/shahaklt/cortexos.git
cd cortexos
tools/build-linux.sh --deps --install
```

- `--deps` installs Qt 6, the C++ toolchain and Rust (asks for your sudo password once).
- `--install` installs `dist/linux/cortexos.deb` and registers background recording at sign-in
  (`cortexos background install`).
- Leave out `--install` to only build; the package is `dist/linux/cortexos.deb`.
- `--no-test` skips `cargo test` for a faster build.

Then open the app with `cortexos open` (or `cortexos open body` for the brain and spinal cord), or
from your app launcher.

To update later: `git pull && tools/build-linux.sh --install`.

## Fedora and Arch

`tools/build-linux.sh --deps` installs the Qt 6 and toolchain packages with `dnf` or `pacman` and
builds both programs. There is no `.deb` there. Run them from the build folder:

```sh
target/release/cortexos background install    # record at sign-in
desktop/build/cortexos-desktop "$PWD/target/release/cortexos" "$HOME/.local/share/cortexos/record.db"
```

## Optional: older distros (Ubuntu 24.04, Debian 12)

You don't need Docker for a normal build. Only if your distro's Qt is older than 6.7 (Ubuntu 24.04
ships 6.4) can you build in a container instead, if you already have Docker:

```sh
tools/build-linux.sh --docker
```

This builds a clone of your committed tree inside `ubuntu:26.04` and copies only the `.deb` back to
`dist/linux/`. Your own build folders are left alone. That `.deb` depends on Ubuntu 26.04's Qt, so
on an older distro use the AppImage/Flatpak recipes in `packaging/linux` instead. Container builds
are mostly useful for checking that the code compiles on Linux.

## What gets recorded on Linux

Focus and window titles (X11, wlroots Wayland, KDE and GNOME through their extensions), idle,
clipboard, shell and browser history, files in Documents/Desktop, downloads, AI chats, git, the
focus coach, triggers and encrypted backups. The screen-grab hotkey is Windows-only for now.
