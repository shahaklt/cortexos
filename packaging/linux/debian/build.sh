#!/bin/sh
set -eu

if [ "$#" -ne 3 ]; then
    echo "Usage: $0 OUTPUT.deb BACKEND_BINARY DESKTOP_BINARY" >&2
    echo "Build both binaries on the target Debian release before packaging." >&2
    exit 2
fi

repo=$(CDPATH='' cd -- "$(dirname -- "$0")/../../.." && pwd -P)
output=$(realpath -m -- "$1")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
"$repo/packaging/linux/stage.sh" "$work/package" "$2" "$3"
mkdir -p "$work/debian" "$work/package/DEBIAN"
cp "$repo/packaging/linux/debian/control" "$work/debian/control"

# Resolve ELF dependencies against the Debian packages on the build host.
dependencies=$(
    cd "$work"
    dpkg-shlibdeps -O -e package/usr/bin/cortexos -e package/usr/lib/cortexos/cortexos-desktop
)
case "$dependencies" in
    shlibs:Depends=*) dependencies=${dependencies#shlibs:Depends=} ;;
    *) echo "Could not resolve Debian shared-library dependencies" >&2; exit 1 ;;
esac
qml_dependencies='qml6-module-qtcore, qml6-module-qtqml-workerscript, qml6-module-qtquick, qml6-module-qtquick-controls, qml6-module-qtquick-dialogs, qml6-module-qtquick-layouts, qml6-module-qtquick-templates, qml6-module-qtquick-window, qml6-module-qtwebchannel, qml6-module-qtwebengine'
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$repo/Cargo.toml" | head -n 1)
{
    # dpkg-shlibdeps needs Architecture in the source stanza; the binary one is set below.
    sed -n '/^Package:/,$p' "$work/debian/control" | grep -v '^Architecture:'
    sed -n '/^Maintainer:/p' "$work/debian/control"
    printf 'Version: %s\nArchitecture: %s\n' "$version" "$(dpkg --print-architecture)"
    printf 'Depends: %s, %s, libqt6sql6-sqlite, util-linux\n' "$dependencies" "$qml_dependencies"
    printf 'Recommends: git, tesseract-ocr, qt6-wayland\n'
} > "$work/package/DEBIAN/control"
dpkg-deb --root-owner-group --build "$work/package" "$output"
